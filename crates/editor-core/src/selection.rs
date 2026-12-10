use crate::buffer::TextBuffer;

/// A single cursor or selection range in char indices.
/// `anchor` is where the selection started; `head` is the active caret position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    pub preferred_col: Option<usize>,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
            preferred_col: None,
        }
    }

    pub fn range(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            preferred_col: None,
        }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }

    pub fn len(&self) -> usize {
        self.end() - self.start()
    }

    pub fn clamp(&mut self, max_len: usize) {
        self.anchor = self.anchor.min(max_len);
        self.head = self.head.min(max_len);
    }
}

/// First-class multi-cursor & multi-selection set (always non-empty, sorted, non-overlapping).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSet {
    selections: Vec<Selection>,
    primary: usize,
}

impl Default for SelectionSet {
    fn default() -> Self {
        Self::single(0)
    }
}

impl SelectionSet {
    pub fn single(pos: usize) -> Self {
        Self {
            selections: vec![Selection::caret(pos)],
            primary: 0,
        }
    }

    pub fn from_selection(sel: Selection) -> Self {
        Self {
            selections: vec![sel],
            primary: 0,
        }
    }

    pub fn from_vec(mut selections: Vec<Selection>, primary: usize) -> Self {
        if selections.is_empty() {
            return Self::single(0);
        }
        let primary = primary.min(selections.len() - 1);
        let mut set = Self {
            selections: std::mem::take(&mut selections),
            primary,
        };
        set.normalize();
        set
    }

    pub fn selections(&self) -> &[Selection] {
        &self.selections
    }

    pub fn selections_mut(&mut self) -> &mut [Selection] {
        &mut self.selections
    }

    pub fn len(&self) -> usize {
        self.selections.len()
    }

    /// Always `false`: a set holds at least one selection.
    pub fn is_empty(&self) -> bool {
        self.selections.is_empty()
    }

    pub fn is_multi(&self) -> bool {
        self.selections.len() > 1
    }

    pub fn primary(&self) -> Selection {
        self.selections[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    pub fn set_primary(&mut self, sel: Selection) {
        self.selections.clear();
        self.selections.push(sel);
        self.primary = 0;
    }

    pub fn collapse_to_primary(&mut self) {
        let p = self.primary();
        self.selections.clear();
        self.selections.push(Selection::caret(p.head));
        self.primary = 0;
    }

    pub fn add(&mut self, sel: Selection) {
        self.selections.push(sel);
        self.primary = self.selections.len() - 1;
        self.normalize();
    }

    /// Sublime-style Ctrl+Click: if a caret already exists at `pos` (and >1 cursors), remove it;
    /// otherwise add a new caret at `pos`.
    pub fn toggle_or_add_caret(&mut self, pos: usize) {
        if self.selections.len() > 1 {
            if let Some(idx) = self
                .selections
                .iter()
                .position(|s| s.is_empty() && s.head == pos)
            {
                self.selections.remove(idx);
                if self.primary >= self.selections.len() {
                    self.primary = self.selections.len() - 1;
                }
                return;
            }
        }
        self.add(Selection::caret(pos));
    }

    /// Build rectangular / column selection across lines `[start_line..=end_line]`.
    pub fn rectangular(
        buffer: &TextBuffer,
        anchor_line: usize,
        anchor_col: usize,
        head_line: usize,
        head_col: usize,
    ) -> Self {
        let min_line = anchor_line.min(head_line);
        let max_line = anchor_line
            .max(head_line)
            .min(buffer.len_lines().saturating_sub(1));
        let mut sels = Vec::with_capacity(max_line - min_line + 1);
        for line in min_line..=max_line {
            let line_len = buffer.line_len_chars_no_eol(line);
            let a_col = anchor_col.min(line_len);
            let h_col = head_col.min(line_len);
            let a = buffer.line_col_to_char(line, a_col);
            let h = buffer.line_col_to_char(line, h_col);
            sels.push(Selection::range(a, h));
        }
        let primary = if head_line >= anchor_line {
            sels.len().saturating_sub(1)
        } else {
            0
        };
        Self::from_vec(sels, primary)
    }

    pub fn clamp(&mut self, max_len: usize) {
        for s in &mut self.selections {
            s.clamp(max_len);
        }
        self.normalize();
    }

    /// Sort selections by start position and merge overlapping/duplicate selections,
    /// preserving the primary selection index as accurately as possible.
    pub fn normalize(&mut self) {
        if self.selections.is_empty() {
            self.selections.push(Selection::caret(0));
            self.primary = 0;
            return;
        }

        let primary_sel = self.selections[self.primary.min(self.selections.len() - 1)];
        self.selections.sort_by_key(|s| (s.start(), s.end()));

        let mut merged: Vec<Selection> = Vec::with_capacity(self.selections.len());
        let mut new_primary = 0usize;

        for sel in self.selections.drain(..) {
            let is_primary = sel == primary_sel;
            if let Some(last) = merged.last_mut() {
                let overlaps = if last.is_empty() && sel.is_empty() {
                    last.head == sel.head
                } else if last.is_empty() || sel.is_empty() {
                    sel.start() <= last.end() && sel.end() >= last.start()
                } else {
                    sel.start() < last.end()
                };

                if overlaps {
                    let new_start = last.start().min(sel.start());
                    let new_end = last.end().max(sel.end());
                    let reversed = sel.is_reversed();
                    *last = if reversed {
                        Selection::range(new_end, new_start)
                    } else {
                        Selection::range(new_start, new_end)
                    };
                    if is_primary {
                        new_primary = merged.len() - 1;
                    }
                    continue;
                }
            }
            if is_primary {
                new_primary = merged.len();
            }
            merged.push(sel);
        }

        self.selections = merged;
        self.primary = new_primary.min(self.selections.len().saturating_sub(1));
    }

    /// Total selected character count across all selections.
    pub fn total_selected_chars(&self) -> usize {
        self.selections.iter().map(|s| s.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_merge_overlapping() {
        let set = SelectionSet::from_vec(
            vec![
                Selection::range(10, 15),
                Selection::range(2, 6),
                Selection::range(4, 8),
                Selection::caret(10),
            ],
            0,
        );
        assert_eq!(set.len(), 2);
        assert_eq!(set.selections()[0].start(), 2);
        assert_eq!(set.selections()[0].end(), 8);
        assert_eq!(set.selections()[1].start(), 10);
        assert_eq!(set.selections()[1].end(), 15);
    }

    #[test]
    fn test_rectangular_selection() {
        let buf = TextBuffer::from_str("abcdef\n123456\nxyz");
        let set = SelectionSet::rectangular(&buf, 0, 1, 2, 4);
        assert_eq!(set.len(), 3);
        assert_eq!(
            buf.slice_to_string(set.selections()[0].start(), set.selections()[0].end()),
            "bcd"
        );
        assert_eq!(
            buf.slice_to_string(set.selections()[1].start(), set.selections()[1].end()),
            "234"
        );
        assert_eq!(
            buf.slice_to_string(set.selections()[2].start(), set.selections()[2].end()),
            "yz"
        );
    }
}
