use std::time::{Duration, Instant};

use crate::buffer::TextBuffer;
use crate::selection::SelectionSet;

/// A single atomic text edit in char coordinates, recorded in execution order.
#[derive(Debug, Clone)]
pub struct EditOp {
    pub start: usize,
    pub removed: String,
    pub inserted: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeKind {
    InsertChar,
    OverwriteChar,
    DeleteBack,
    DeleteForward,
}

/// Position shift caused by one applied edit, in the order edits were applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditDelta {
    pub start: usize,
    pub removed: usize,
    pub inserted: usize,
}

impl EditDelta {
    /// Where `pos` ends up after this edit. A position inside the replaced text (or exactly at a
    /// pure insertion point) goes to the end of the new text when `assoc_end`, else to its start.
    pub fn map(&self, pos: usize, assoc_end: bool) -> usize {
        let end = self.start + self.removed;
        if self.removed == 0 && pos == self.start {
            if assoc_end {
                pos + self.inserted
            } else {
                pos
            }
        } else if pos < self.start {
            pos
        } else if pos >= end {
            pos - self.removed + self.inserted
        } else if assoc_end {
            self.start + self.inserted
        } else {
            self.start
        }
    }
}

/// An undoable group of edits (e.g., typing a word, multi-cursor edit, or Replace All).
#[derive(Debug, Clone)]
pub struct Transaction {
    #[allow(dead_code)]
    pub id: u64,
    pub ops: Vec<EditOp>,
    pub before: SelectionSet,
    pub after: SelectionSet,
    pub merge_kind: Option<MergeKind>,
    pub timestamp: Instant,
}

/// Default cap on the text held by undo + redo, so a long session of large Replace Alls can't
/// grow memory without bound. The newest step is always kept, whatever its size.
pub const DEFAULT_UNDO_BUDGET_BYTES: usize = 256 * 1024 * 1024;

fn tx_bytes(tx: &Transaction) -> usize {
    tx.ops
        .iter()
        .map(|op| op.removed.len() + op.inserted.len())
        .sum()
}

/// Transactional Undo/Redo stack with exact clean/dirty save-point tracking (including
/// non-blocking background saves while the user continues typing). The oldest steps are dropped
/// once the stored text exceeds a byte budget.
#[derive(Debug, Clone)]
pub struct UndoHistory {
    undo_stack: Vec<Transaction>,
    redo_stack: Vec<Transaction>,
    /// Monotonic state ID (`0` = initial clean state, otherwise `Transaction.id` at top of `undo_stack`)
    /// corresponding to the last completed save on disk. `None` if marked permanently dirty.
    save_state_id: Option<u64>,
    /// State ID currently being written to disk by an in-flight background save.
    /// Prevents coalescing subsequent keystrokes into the state being saved.
    pending_save_state_id: Option<u64>,
    /// State below the oldest undo step: `0`, or the last step dropped to stay within budget.
    base_state_id: u64,
    next_tx_id: u64,
    coalesce_window: Duration,
    /// Bytes of text held by both stacks.
    stored_bytes: usize,
    budget_bytes: usize,
}

impl Default for UndoHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoHistory {
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            save_state_id: Some(0),
            pending_save_state_id: None,
            base_state_id: 0,
            next_tx_id: 1,
            coalesce_window: Duration::from_millis(650),
            stored_bytes: 0,
            budget_bytes: DEFAULT_UNDO_BUDGET_BYTES,
        }
    }

    /// Cap the text kept for undo/redo, dropping the oldest steps when over it.
    pub fn set_budget_bytes(&mut self, budget: usize) {
        self.budget_bytes = budget;
        self.enforce_budget();
    }

    /// Bytes of text currently held for undo/redo.
    pub fn stored_bytes(&self) -> usize {
        self.stored_bytes
    }

    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    fn enforce_budget(&mut self) {
        let mut drop = 0;
        while self.stored_bytes > self.budget_bytes && drop + 1 < self.undo_stack.len() {
            self.stored_bytes -= tx_bytes(&self.undo_stack[drop]);
            drop += 1;
        }
        // Undoing everything that is left leads to the state after the last dropped step, which is
        // not the text the history started with
        if let Some(tx) = self.undo_stack.drain(..drop).next_back() {
            self.base_state_id = tx.id;
        }
    }

    pub fn current_state_id(&self) -> u64 {
        self.undo_stack
            .last()
            .map_or(self.base_state_id, |tx| tx.id)
    }

    pub fn is_dirty(&self) -> bool {
        self.save_state_id != Some(self.current_state_id())
    }

    pub fn mark_saved(&mut self) {
        let cur = self.current_state_id();
        self.save_state_id = Some(cur);
        if self.pending_save_state_id == Some(cur) {
            self.pending_save_state_id = None;
        }
    }

    /// Snapshot current state ID for an asynchronous save in flight.
    pub fn begin_async_save(&mut self) -> u64 {
        let cur = self.current_state_id();
        self.pending_save_state_id = Some(cur);
        cur
    }

    /// Mark a completed asynchronous save at `saved_state_id` (accurate even if the user kept typing).
    pub fn complete_async_save(&mut self, saved_state_id: u64) {
        self.save_state_id = Some(saved_state_id);
        if self.pending_save_state_id == Some(saved_state_id) {
            self.pending_save_state_id = None;
        }
    }

    pub fn clear_pending_async_save(&mut self, saved_state_id: u64) {
        if self.pending_save_state_id == Some(saved_state_id) {
            self.pending_save_state_id = None;
        }
    }

    pub fn mark_dirty_always(&mut self) {
        self.save_state_id = None;
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.stored_bytes = 0;
        self.base_state_id = 0;
        self.save_state_id = Some(0);
        self.pending_save_state_id = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Record a transaction that has ALREADY been applied to the buffer.
    pub fn push(&mut self, mut tx: Transaction) {
        if tx.ops.is_empty() {
            return;
        }
        let dropped_redo: usize = self.redo_stack.iter().map(tx_bytes).sum();
        self.stored_bytes -= dropped_redo;
        self.redo_stack.clear();

        // Try coalescing rapid single-cursor character inserts / overwrites / backspaces
        // (never coalesce across a completed or in-flight save point so Ctrl+S stays an exact undo stop)
        let cur_id = self.current_state_id();
        let at_save_point =
            self.save_state_id == Some(cur_id) || self.pending_save_state_id == Some(cur_id);
        if !at_save_point {
            if let (Some(new_kind), Some(last)) = (tx.merge_kind, self.undo_stack.last_mut()) {
                if last.merge_kind == Some(new_kind)
                    && tx.timestamp.duration_since(last.timestamp) <= self.coalesce_window
                    && tx.ops.len() == 1
                    && last.ops.len() == 1
                {
                    let new_op = &tx.ops[0];
                    let last_op = &mut last.ops[0];
                    let merged = match new_kind {
                        MergeKind::InsertChar => {
                            let last_end = last_op.start + last_op.inserted.chars().count();
                            // Break typing groups on whitespace/newline boundaries
                            let is_word_break = new_op.inserted.contains('\n');
                            if new_op.removed.is_empty()
                                && new_op.start == last_end
                                && !is_word_break
                            {
                                last_op.inserted.push_str(&new_op.inserted);
                                true
                            } else {
                                false
                            }
                        }
                        MergeKind::OverwriteChar => {
                            let last_end = last_op.start + last_op.inserted.chars().count();
                            let is_word_break =
                                new_op.inserted.contains('\n') || new_op.removed.contains('\n');
                            if new_op.start == last_end && !is_word_break {
                                last_op.removed.push_str(&new_op.removed);
                                last_op.inserted.push_str(&new_op.inserted);
                                true
                            } else {
                                false
                            }
                        }
                        MergeKind::DeleteBack => {
                            let new_end = new_op.start + new_op.removed.chars().count();
                            if new_op.inserted.is_empty()
                                && last_op.inserted.is_empty()
                                && new_end == last_op.start
                            {
                                last_op.start = new_op.start;
                                last_op.removed.insert_str(0, &new_op.removed);
                                true
                            } else {
                                false
                            }
                        }
                        MergeKind::DeleteForward => {
                            if new_op.inserted.is_empty()
                                && last_op.inserted.is_empty()
                                && new_op.start == last_op.start
                            {
                                last_op.removed.push_str(&new_op.removed);
                                true
                            } else {
                                false
                            }
                        }
                    };

                    if merged {
                        self.stored_bytes += tx_bytes(&tx);
                        last.id = self.next_tx_id;
                        self.next_tx_id += 1;
                        last.after = tx.after;
                        last.timestamp = tx.timestamp;
                        self.enforce_budget();
                        return;
                    }
                }
            }
        }

        tx.id = self.next_tx_id;
        self.next_tx_id += 1;
        self.stored_bytes += tx_bytes(&tx);
        self.undo_stack.push(tx);
        self.enforce_budget();
    }

    /// Undo the latest transaction, mutating `buffer`. Returns the restored `SelectionSet` and the
    /// edits made, in application order.
    pub fn undo(&mut self, buffer: &mut TextBuffer) -> Option<(SelectionSet, Vec<EditDelta>)> {
        let tx = self.undo_stack.pop()?;
        let mut deltas = Vec::with_capacity(tx.ops.len());
        for op in tx.ops.iter().rev() {
            let ins_len = op.inserted.chars().count();
            if ins_len > 0 {
                buffer.remove(op.start, op.start + ins_len);
            }
            if !op.removed.is_empty() {
                buffer.insert(op.start, &op.removed);
            }
            deltas.push(EditDelta {
                start: op.start,
                removed: ins_len,
                inserted: op.removed.chars().count(),
            });
        }
        let restored = tx.before.clone();
        self.redo_stack.push(tx);
        Some((restored, deltas))
    }

    /// Redo the latest undone transaction, mutating `buffer`. Returns the restored `SelectionSet`
    /// and the edits made, in application order.
    pub fn redo(&mut self, buffer: &mut TextBuffer) -> Option<(SelectionSet, Vec<EditDelta>)> {
        let tx = self.redo_stack.pop()?;
        let mut deltas = Vec::with_capacity(tx.ops.len());
        for op in &tx.ops {
            let rem_len = op.removed.chars().count();
            if rem_len > 0 {
                buffer.remove(op.start, op.start + rem_len);
            }
            if !op.inserted.is_empty() {
                buffer.insert(op.start, &op.inserted);
            }
            deltas.push(EditDelta {
                start: op.start,
                removed: rem_len,
                inserted: op.inserted.chars().count(),
            });
        }
        let restored = tx.after.clone();
        self.undo_stack.push(tx);
        Some((restored, deltas))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_undo_redo_and_save_point() {
        let mut buf = TextBuffer::from_str("hello");
        let mut hist = UndoHistory::new();
        assert!(!hist.is_dirty());

        buf.insert(5, " world");
        hist.push(Transaction {
            id: 0,
            ops: vec![EditOp {
                start: 5,
                removed: String::new(),
                inserted: " world".into(),
            }],
            before: SelectionSet::single(5),
            after: SelectionSet::single(11),
            merge_kind: None,
            timestamp: Instant::now(),
        });
        assert!(hist.is_dirty());
        assert_eq!(buf.to_string_full(), "hello world");

        hist.mark_saved();
        assert!(!hist.is_dirty());

        hist.undo(&mut buf);
        assert_eq!(buf.to_string_full(), "hello");
        assert!(hist.is_dirty());

        hist.redo(&mut buf);
        assert_eq!(buf.to_string_full(), "hello world");
        assert!(!hist.is_dirty());
    }

    #[test]
    fn test_edit_delta_maps_positions() {
        // "abcdef": replace "cd" (2..4) with "XYZ"
        let d = EditDelta {
            start: 2,
            removed: 2,
            inserted: 3,
        };
        assert_eq!(d.map(1, false), 1);
        assert_eq!(d.map(2, false), 2);
        assert_eq!(d.map(3, false), 2);
        assert_eq!(d.map(3, true), 5);
        assert_eq!(d.map(4, true), 5);
        assert_eq!(d.map(6, false), 7);

        // Pure insertion at 2: a range start stays before it, a range end moves past it
        let ins = EditDelta {
            start: 2,
            removed: 0,
            inserted: 4,
        };
        assert_eq!(ins.map(2, false), 2);
        assert_eq!(ins.map(2, true), 6);
    }

    fn insert_tx(hist: &mut UndoHistory, buf: &mut TextBuffer, at: usize, text: &str) {
        buf.insert(at, text);
        hist.push(Transaction {
            id: 0,
            ops: vec![EditOp {
                start: at,
                removed: String::new(),
                inserted: text.into(),
            }],
            before: SelectionSet::single(at),
            after: SelectionSet::single(at + text.chars().count()),
            merge_kind: None,
            timestamp: Instant::now(),
        });
    }

    #[test]
    fn undoing_to_the_oldest_kept_step_is_not_the_saved_text() {
        let mut buf = TextBuffer::new();
        let mut hist = UndoHistory::new();
        hist.set_budget_bytes(10);
        for _ in 0..5 {
            insert_tx(&mut hist, &mut buf, 0, "abcd");
        }
        while hist.undo(&mut buf).is_some() {}
        assert_eq!(buf.to_string_full(), "abcd".repeat(3));
        assert!(hist.is_dirty());

        // That state can be saved and recognised again
        hist.mark_saved();
        hist.redo(&mut buf);
        assert!(hist.is_dirty());
        hist.undo(&mut buf);
        assert!(!hist.is_dirty());
    }

    #[test]
    fn test_budget_drops_oldest_steps_but_keeps_newest() {
        let mut buf = TextBuffer::new();
        let mut hist = UndoHistory::new();
        hist.set_budget_bytes(10);
        for _ in 0..5 {
            insert_tx(&mut hist, &mut buf, 0, "abcd");
        }
        assert_eq!(hist.undo_depth(), 2);
        assert_eq!(hist.stored_bytes(), 8);
        assert!(hist.is_dirty());

        // A single step bigger than the budget is still undoable
        insert_tx(&mut hist, &mut buf, 0, "0123456789ABCDEF");
        assert_eq!(hist.undo_depth(), 1);
        hist.undo(&mut buf);
        assert_eq!(buf.to_string_full(), "abcd".repeat(5));

        // Undone steps count until a new edit discards them
        assert_eq!(hist.stored_bytes(), 16);
        insert_tx(&mut hist, &mut buf, 0, "x");
        assert_eq!(hist.stored_bytes(), 1);
    }
}
