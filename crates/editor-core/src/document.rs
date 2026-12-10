use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use ropey::Rope;

use crate::async_io::{save_rope_streaming, AsyncLoadKind};
use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::TextBuffer;
use crate::config::Settings;
use crate::encoding::{can_encode, decode_bytes, detect_encoding, EncodingId, LineEnding};
use crate::history::{EditOp, MergeKind, Transaction, UndoHistory};
use crate::search::{self, SearchMatch, SearchOptions};
use crate::selection::{Selection, SelectionSet};
use crate::syntax::{SyntaxCache, SyntaxManager};
use crate::wrap::WrapIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorMove {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

/// In-flight background file load attached to a placeholder / reloading `Document`.
pub struct LoadingState {
    pub request_id: u64,
    pub kind: AsyncLoadKind,
    pub bytes_read: u64,
    pub total_bytes: u64,
    pub cancel: Arc<AtomicBool>,
    pub prev_read_only: bool,
}

impl LoadingState {
    pub fn percent(&self) -> u32 {
        (self.bytes_read.min(self.total_bytes) * 100)
            .checked_div(self.total_bytes)
            .unwrap_or(0) as u32
    }
}

pub struct Document {
    pub id: u64,
    pub buffer: TextBuffer,
    pub selections: SelectionSet,
    pub history: UndoHistory,
    pub encoding: EncodingId,
    pub line_ending: LineEnding,
    pub file_path: Option<PathBuf>,
    pub title_override: Option<String>,
    pub read_only: bool,
    pub pinned: bool,
    pub wait_tokens: Vec<Arc<dyn Send + Sync>>,
    pub syntax_name: String,
    pub syntax_cache: SyntaxCache,
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub word_wrap: bool,
    pub is_large_file: bool,
    pub disk_size_bytes: u64,
    pub last_mtime: Option<SystemTime>,
    pub externally_modified: bool,
    /// Word-wrap row cache; must be invalidated whenever `buffer` changes.
    pub wrap_index: RefCell<WrapIndex>,
    /// Disk mtime the user has already been warned about; saving again overwrites that version.
    overwrite_warned_mtime: Option<SystemTime>,
    /// `(encoding, version)` of the last save refused because it would lose characters.
    lossy_warned: Option<(EncodingId, u64)>,
    /// Disk mtime already reported by `check_external_change`.
    noticed_mtime: Option<SystemTime>,
    pub scroll_y: f32,
    pub scroll_x: f32,
    pub version: u64,
    pub loading: Option<LoadingState>,
    /// `save_id` of a background save currently writing this document's snapshot to disk.
    pub saving: Option<u64>,
    /// A further save was requested while one was in flight; re-run once it completes.
    pub save_queued: bool,
    /// `(line, col)` (1-based) to jump to once background loading finishes.
    pub pending_goto: Option<(usize, Option<usize>)>,
}

impl Document {
    pub fn new_untitled(id: u64, settings: &Settings, theme_syntax_name: &str) -> Self {
        Self {
            id,
            buffer: TextBuffer::new(),
            selections: SelectionSet::single(0),
            history: UndoHistory::new(),
            encoding: settings.default_encoding_id(),
            line_ending: settings.default_line_ending_id(),
            file_path: None,
            title_override: None,
            read_only: false,
            pinned: false,
            wait_tokens: Vec::new(),
            syntax_name: "Plain Text".into(),
            syntax_cache: SyntaxCache::new("Plain Text".into(), theme_syntax_name.into()),
            tab_size: settings.tab_size,
            insert_spaces: settings.insert_spaces,
            word_wrap: settings.word_wrap,
            is_large_file: false,
            disk_size_bytes: 0,
            last_mtime: None,
            externally_modified: false,
            overwrite_warned_mtime: None,
            lossy_warned: None,
            noticed_mtime: None,
            wrap_index: RefCell::default(),
            scroll_y: 0.0,
            scroll_x: 0.0,
            version: 0,
            loading: None,
            saving: None,
            save_queued: false,
            pending_goto: None,
        }
    }

    pub fn new_readonly_buffer(
        id: u64,
        title: String,
        content: &str,
        syntax_name: String,
        settings: &Settings,
        theme_syntax_name: &str,
    ) -> Self {
        let mut doc = Self::new_untitled(id, settings, theme_syntax_name);
        doc.title_override = Some(title);
        doc.buffer = TextBuffer::from_str(content);
        doc.read_only = true;
        doc.syntax_name = syntax_name.clone();
        doc.syntax_cache = SyntaxCache::new(syntax_name, theme_syntax_name.into());
        doc.disk_size_bytes = content.len() as u64;
        doc
    }

    pub fn open_from_path(
        id: u64,
        path: PathBuf,
        settings: &Settings,
        syntax_mgr: &SyntaxManager,
        theme_syntax_name: &str,
    ) -> io::Result<Self> {
        let meta = fs::metadata(&path)?;
        let size_bytes = meta.len();
        let mtime = meta.modified().ok();
        let raw_bytes = fs::read(&path)?;
        let default_eol = settings.default_line_ending_id();

        // Fast zero-copy path for standard UTF-8 (with or without BOM) & LF files
        let (buffer, encoding, line_ending) = if !raw_bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            match String::from_utf8(raw_bytes) {
                Ok(utf8_str) => {
                    if !utf8_str.as_bytes().contains(&b'\r') {
                        let eol = if utf8_str.as_bytes().contains(&b'\n') {
                            LineEnding::Lf
                        } else {
                            default_eol
                        };
                        (TextBuffer::from_str(&utf8_str), EncodingId::Utf8, eol)
                    } else {
                        let (norm, eol) = LineEnding::detect_and_normalize(&utf8_str, default_eol);
                        drop(utf8_str);
                        (TextBuffer::from_str(&norm), EncodingId::Utf8, eol)
                    }
                }
                Err(err) => {
                    let bytes = err.into_bytes();
                    let enc = detect_encoding(&bytes, settings.fallback_encoding_id());
                    let (decoded, _) = decode_bytes(&bytes, enc);
                    drop(bytes);
                    let (norm, eol) = LineEnding::detect_and_normalize(&decoded, default_eol);
                    drop(decoded);
                    (TextBuffer::from_str(&norm), enc, eol)
                }
            }
        } else {
            let enc = detect_encoding(&raw_bytes, settings.fallback_encoding_id());
            let (decoded, _) = decode_bytes(&raw_bytes, enc);
            drop(raw_bytes);
            let (norm, eol) = LineEnding::detect_and_normalize(&decoded, default_eol);
            drop(decoded);
            (TextBuffer::from_str(&norm), enc, eol)
        };

        let threshold_bytes = settings.large_file_threshold_mb.saturating_mul(1024 * 1024);
        let is_large_file = threshold_bytes > 0 && size_bytes >= threshold_bytes;

        let syntax_name = if is_large_file || !settings.syntax_highlighting {
            "Plain Text".to_string()
        } else {
            let head = buffer.slice_to_string(0, buffer.len_chars().min(2048));
            syntax_mgr.detect_syntax(Some(&path), &head)
        };

        let (insert_spaces, tab_size) = if settings.detect_indentation && !is_large_file {
            buffer
                .detect_indentation()
                .unwrap_or((settings.insert_spaces, settings.tab_size))
        } else {
            (settings.insert_spaces, settings.tab_size)
        };

        let word_wrap = if is_large_file {
            false
        } else {
            settings.word_wrap
        };

        Ok(Self {
            id,
            buffer,
            selections: SelectionSet::single(0),
            history: UndoHistory::new(),
            encoding,
            line_ending,
            file_path: Some(path),
            title_override: None,
            read_only: false,
            pinned: false,
            wait_tokens: Vec::new(),
            syntax_name: syntax_name.clone(),
            syntax_cache: SyntaxCache::new(syntax_name, theme_syntax_name.into()),
            tab_size,
            insert_spaces,
            word_wrap,
            is_large_file,
            disk_size_bytes: size_bytes,
            last_mtime: mtime,
            externally_modified: false,
            overwrite_warned_mtime: None,
            lossy_warned: None,
            noticed_mtime: None,
            wrap_index: RefCell::default(),
            scroll_y: 0.0,
            scroll_x: 0.0,
            version: 0,
            loading: None,
            saving: None,
            save_queued: false,
            pending_goto: None,
        })
    }

    pub fn display_title(&self) -> String {
        if let Some(ref title) = self.title_override {
            return title.clone();
        }
        if let Some(ref p) = self.file_path {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                return name.to_string();
            }
        }
        "Untitled".to_string()
    }

    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    pub fn set_syntax(&mut self, syntax_name: String, theme_syntax_name: &str) {
        self.syntax_name = syntax_name.clone();
        self.syntax_cache
            .reset(syntax_name, theme_syntax_name.to_string());
    }

    pub fn update_theme(&mut self, theme_syntax_name: &str) {
        self.syntax_cache
            .reset(self.syntax_name.clone(), theme_syntax_name.to_string());
    }

    /// Reopen file from disk using a specific encoding (Sublime's "Reopen with Encoding").
    pub fn reopen_with_encoding(
        &mut self,
        enc: EncodingId,
        default_eol: LineEnding,
    ) -> Result<String, String> {
        let Some(ref path) = self.file_path else {
            self.encoding = enc;
            return Ok(format!("Encoding set to {}", enc.display_name()));
        };

        let raw_bytes = fs::read(path).map_err(|e| format!("Failed to read file: {e}"))?;
        let meta = fs::metadata(path).ok();
        let (decoded, had_errors) = decode_bytes(&raw_bytes, enc);
        let (normalized, line_ending) = LineEnding::detect_and_normalize(&decoded, default_eol);

        self.buffer = TextBuffer::from_str(&normalized);
        self.selections = SelectionSet::single(0);
        self.history.clear();
        self.encoding = enc;
        self.line_ending = line_ending;
        self.disk_size_bytes = raw_bytes.len() as u64;
        self.last_mtime = meta.and_then(|m| m.modified().ok());
        self.externally_modified = false;
        self.syntax_cache.invalidate_from(0);
        self.wrap_index.get_mut().invalidate_from(0);
        self.version += 1;

        if had_errors {
            Ok(format!(
                "Reopened as {} (contains replacement characters)",
                enc.short_name()
            ))
        } else {
            Ok(format!("Reopened as {}", enc.short_name()))
        }
    }

    /// Reload file from disk using auto-detected encoding.
    pub fn reload_from_disk(&mut self, settings: &Settings) -> Result<String, String> {
        let Some(path) = self.file_path.clone() else {
            return Err("Buffer has no file on disk".into());
        };
        let raw_bytes = fs::read(&path).map_err(|e| format!("Failed to reload: {e}"))?;
        let enc = detect_encoding(&raw_bytes, settings.fallback_encoding_id());
        let (decoded, _) = decode_bytes(&raw_bytes, enc);
        let (normalized, eol) =
            LineEnding::detect_and_normalize(&decoded, settings.default_line_ending_id());

        self.replace_with_disk_content(TextBuffer::from_str(&normalized));
        self.encoding = enc;
        self.line_ending = eol;
        self.disk_size_bytes = raw_bytes.len() as u64;
        self.last_mtime = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        self.externally_modified = false;
        self.syntax_cache.invalidate_from(0);
        self.wrap_index.get_mut().invalidate_from(0);
        self.version += 1;
        Ok(format!("Reloaded ({})", enc.short_name()))
    }

    /// Swap in text just read from disk as a single undoable step, leaving the document clean.
    /// Only the differing middle section is stored, so appending to a log stays cheap.
    /// The cursor keeps its line and column. Callers bump `version` and invalidate caches.
    pub(crate) fn replace_with_disk_content(&mut self, new: TextBuffer) {
        let (line, col) = self.buffer.char_to_line_col(self.selections.primary().head);
        let before = self.selections.clone();
        let (old_len, new_len) = (self.buffer.len_chars(), new.len_chars());

        let prefix = self
            .buffer
            .rope()
            .chars()
            .zip(new.rope().chars())
            .take_while(|(a, b)| a == b)
            .count();
        let mut old_tail = self.buffer.rope().chars_at(old_len);
        let mut new_tail = new.rope().chars_at(new_len);
        let mut suffix = 0;
        while suffix < old_len.min(new_len) - prefix && old_tail.prev() == new_tail.prev() {
            suffix += 1;
        }

        let removed = self.buffer.slice_to_string(prefix, old_len - suffix);
        let inserted = new.slice_to_string(prefix, new_len - suffix);
        self.buffer = new;
        self.selections = SelectionSet::single(self.buffer.line_col_to_char(line, col));
        if !removed.is_empty() || !inserted.is_empty() {
            self.history.push(Transaction {
                id: 0,
                ops: vec![EditOp {
                    start: prefix,
                    removed,
                    inserted,
                }],
                before,
                after: self.selections.clone(),
                merge_kind: None,
                timestamp: Instant::now(),
            });
        }
        self.history.mark_saved();
    }

    /// `true` the first time the file on disk is seen to differ from what we loaded or saved.
    pub fn check_external_change(&mut self) -> bool {
        let Some(ref path) = self.file_path else {
            return false;
        };
        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        let Ok(mtime) = meta.modified() else {
            return false;
        };
        if let Some(prev) = self.last_mtime {
            if mtime != prev && self.noticed_mtime != Some(mtime) {
                self.noticed_mtime = Some(mtime);
                self.externally_modified = true;
                return true;
            }
        }
        false
    }

    /// Refuse the first save over a file that changed on disk since we loaded or saved it.
    /// Saving again without a further outside change confirms the overwrite.
    fn confirm_overwrite(&mut self) -> Result<(), String> {
        let Some(ref path) = self.file_path else {
            return Ok(());
        };
        let Ok(disk) = fs::metadata(path).and_then(|m| m.modified()) else {
            return Ok(()); // Missing file: nothing to overwrite
        };
        if self.last_mtime == Some(disk) || self.overwrite_warned_mtime == Some(disk) {
            return Ok(());
        }
        self.overwrite_warned_mtime = Some(disk);
        self.externally_modified = true;
        Err("File changed on disk! Save again to overwrite, or press F5 to reload".into())
    }

    /// Refuse the first save that would lose characters the target encoding can't represent.
    /// Saving again with the same text and encoding confirms the loss.
    fn confirm_lossy(&mut self, enc: EncodingId) -> Result<(), String> {
        let attempt = Some((enc, self.version));
        if self.lossy_warned == attempt || self.buffer.rope().chunks().all(|c| can_encode(c, enc)) {
            return Ok(());
        }
        self.lossy_warned = attempt;
        Err(format!(
            "Not saved: some characters don't exist in {}. Repeat to save anyway",
            enc.short_name()
        ))
    }

    pub fn save(&mut self, trim_trailing: bool) -> Result<String, String> {
        if self.read_only {
            return Err("Buffer is read-only".into());
        }
        let Some(path) = self.file_path.clone() else {
            return Err("NEEDS_SAVE_AS".into());
        };
        self.confirm_overwrite()?;
        self.confirm_lossy(self.encoding)?;
        self.write_to_path(&path, self.encoding, trim_trailing)
    }

    pub fn save_as(
        &mut self,
        path: PathBuf,
        trim_trailing: bool,
        auto_syntax: bool,
        syntax_mgr: &SyntaxManager,
        theme_syntax_name: &str,
    ) -> Result<String, String> {
        self.confirm_lossy(self.encoding)?;
        let msg = self.write_to_path(&path, self.encoding, trim_trailing)?;
        self.file_path = Some(path.clone());
        self.title_override = None;
        self.read_only = false;
        if auto_syntax {
            let head = self
                .buffer
                .slice_to_string(0, self.buffer.len_chars().min(2048));
            let detected = syntax_mgr.detect_syntax(Some(&path), &head);
            self.set_syntax(detected, theme_syntax_name);
        }
        Ok(msg)
    }

    /// Save with a specific encoding (Sublime's "Save with Encoding").
    pub fn save_with_encoding(
        &mut self,
        enc: EncodingId,
        trim_trailing: bool,
    ) -> Result<String, String> {
        if self.read_only {
            return Err("Buffer is read-only".into());
        }
        self.confirm_overwrite()?;
        if self.file_path.is_some() {
            self.confirm_lossy(enc)?;
        }
        self.encoding = enc;
        if let Some(path) = self.file_path.clone() {
            self.write_to_path(&path, enc, trim_trailing)
        } else {
            self.history.mark_dirty_always();
            Ok(format!(
                "Encoding set to {} (save file to write)",
                enc.short_name()
            ))
        }
    }

    fn write_to_path(
        &mut self,
        path: &Path,
        enc: EncodingId,
        trim_trailing: bool,
    ) -> Result<String, String> {
        if trim_trailing {
            self.trim_trailing_whitespace();
        }
        let meta = save_rope_streaming(self.buffer.rope(), path, enc, self.line_ending)?;
        self.encoding = enc;
        self.disk_size_bytes = meta.bytes_written;
        self.last_mtime = meta.mtime;
        self.externally_modified = false;
        self.history.mark_saved();
        if meta.had_unrepresentable {
            Ok(format!(
                "Saved as {} (warning: some chars were unrepresentable)",
                enc.short_name()
            ))
        } else {
            Ok(format!(
                "Saved ({}, {})",
                enc.short_name(),
                self.line_ending.display_name()
            ))
        }
    }

    /// Prepare a non-blocking save: optionally trims whitespace, then captures an $O(1)$ `Rope`
    /// snapshot plus the undo-state ID being written. Returns `Ok(None)` if a save is already in
    /// flight (the request is queued and re-run on completion).
    pub fn prepare_async_save(
        &mut self,
        trim_trailing: bool,
        save_id: u64,
    ) -> Result<Option<(Rope, PathBuf, u64)>, String> {
        if self.read_only {
            return Err("Buffer is read-only".into());
        }
        if self.loading.is_some() {
            return Err("File is still loading".into());
        }
        let Some(path) = self.file_path.clone() else {
            return Err("NEEDS_SAVE_AS".into());
        };
        if self.saving.is_some() {
            self.save_queued = true;
            return Ok(None);
        }
        self.confirm_overwrite()?;
        self.confirm_lossy(self.encoding)?;
        if trim_trailing {
            self.trim_trailing_whitespace();
        }
        let state_id = self.history.begin_async_save();
        self.saving = Some(save_id);
        Ok(Some((self.buffer.rope().clone(), path, state_id)))
    }

    pub fn set_line_ending(&mut self, eol: LineEnding) {
        if self.line_ending != eol {
            self.line_ending = eol;
            self.history.mark_dirty_always();
        }
    }

    fn bump_edit(&mut self, earliest_line: usize) {
        self.syntax_cache.invalidate_from(earliest_line);
        self.wrap_index.get_mut().invalidate_from(earliest_line);
        self.version += 1;
    }

    /// Apply a batch of non-overlapping edits `(start_char, end_char, replacement)` atomically.
    /// Edits are sorted and executed in reverse order; undo restores the entire batch in 1 step.
    pub fn apply_edits_atomic(
        &mut self,
        mut edits: Vec<(usize, usize, String)>,
        new_selections: Option<SelectionSet>,
        merge_kind: Option<MergeKind>,
    ) -> usize {
        if self.read_only || edits.is_empty() {
            return 0;
        }
        let before = self.selections.clone();
        edits.sort_by_key(|(s, e, _)| (*s, *e));

        let earliest_char = edits[0].0.min(self.buffer.len_chars());
        let earliest_line = self.buffer.char_to_line_col(earliest_char).0;

        let mut ops = Vec::with_capacity(edits.len());
        let mut resulting_carets = Vec::with_capacity(edits.len());

        // Apply in reverse order so earlier indices remain valid
        for (start, end, replacement) in edits.into_iter().rev() {
            let removed = self.buffer.remove(start, end);
            if !replacement.is_empty() {
                self.buffer.insert(start, &replacement);
            }
            let ins_len = replacement.chars().count();
            resulting_carets.push((start, end.saturating_sub(start), ins_len));
            ops.push(EditOp {
                start,
                removed,
                inserted: replacement,
            });
        }

        // Compute resulting carets in forward order if caller didn't supply explicit selections
        let after = if let Some(sels) = new_selections {
            sels
        } else {
            resulting_carets.reverse();
            let mut delta: isize = 0;
            let mut sels = Vec::with_capacity(resulting_carets.len());
            for (orig_start, rem_len, ins_len) in resulting_carets {
                let pos = ((orig_start as isize) + delta + (ins_len as isize)).max(0) as usize;
                sels.push(Selection::caret(pos));
                delta += (ins_len as isize) - (rem_len as isize);
            }
            let primary = before.primary_index().min(sels.len().saturating_sub(1));
            SelectionSet::from_vec(sels, primary)
        };

        let count = ops.len();
        self.selections = after.clone();
        self.selections.clamp(self.buffer.len_chars());

        self.history.push(Transaction {
            id: 0,
            ops,
            before,
            after: self.selections.clone(),
            merge_kind,
            timestamp: Instant::now(),
        });
        self.bump_edit(earliest_line);
        count
    }

    pub fn insert_text(&mut self, text: &str, merge_kind: Option<MergeKind>) {
        if self.read_only || text.is_empty() {
            return;
        }
        let edits: Vec<(usize, usize, String)> = self
            .selections
            .selections()
            .iter()
            .map(|s| (s.start(), s.end(), text.to_string()))
            .collect();
        let mk = if edits.len() == 1 && self.selections.primary().is_empty() {
            merge_kind
        } else {
            None
        };
        self.apply_edits_atomic(edits, None, mk);
    }

    /// Overwrite-mode character entry: replaces active selections as normal, or for empty carets
    /// overwrites up to `grapheme_count` graphemes ahead on the same line (never consuming `\n`).
    pub fn overwrite_text(&mut self, text: &str, merge_kind: Option<MergeKind>) {
        if self.read_only || text.is_empty() {
            return;
        }
        let first_line_piece = text.split('\n').next().unwrap_or("");
        let grapheme_count = first_line_piece.graphemes(true).count();
        let sels = self.selections.selections();
        let mut edits = Vec::with_capacity(sels.len());

        for (i, s) in sels.iter().enumerate() {
            if !s.is_empty() || grapheme_count == 0 {
                edits.push((s.start(), s.end(), text.to_string()));
            } else {
                let (line, _) = self.buffer.char_to_line_col(s.head);
                let line_end = self.buffer.line_end_char_no_eol(line);
                let next_sel_limit = sels.get(i + 1).map(|ns| ns.start()).unwrap_or(usize::MAX);
                let max_end = line_end.min(next_sel_limit);

                let mut end = s.head;
                for _ in 0..grapheme_count {
                    if end >= max_end {
                        break;
                    }
                    let next = self.buffer.next_grapheme_boundary(end);
                    if next <= end {
                        break;
                    }
                    end = next.min(max_end);
                }
                edits.push((s.head, end, text.to_string()));
            }
        }

        let mk = if edits.len() == 1 && self.selections.primary().is_empty() {
            merge_kind
        } else {
            None
        };
        self.apply_edits_atomic(edits, None, mk);
    }

    /// Type interactive text into the buffer, honoring Insert vs. Overwrite mode.
    pub fn type_text(&mut self, text: &str, overwrite: bool) {
        if overwrite {
            self.overwrite_text(text, Some(MergeKind::OverwriteChar));
        } else {
            self.insert_text(text, Some(MergeKind::InsertChar));
        }
    }

    pub fn insert_tab(&mut self) {
        if self.read_only {
            return;
        }
        // If any selection spans multiple lines, indent those lines instead
        let any_multiline = self.selections.selections().iter().any(|s| {
            !s.is_empty()
                && self.buffer.char_to_line_col(s.start()).0
                    != self.buffer.char_to_line_col(s.end()).0
        });
        if any_multiline {
            self.indent_lines();
            return;
        }

        if self.insert_spaces {
            let edits: Vec<(usize, usize, String)> = self
                .selections
                .selections()
                .iter()
                .map(|s| {
                    let (_, col) = self.buffer.char_to_line_col(s.start());
                    let spaces = self.tab_size - (col % self.tab_size);
                    (s.start(), s.end(), " ".repeat(spaces))
                })
                .collect();
            self.apply_edits_atomic(edits, None, None);
        } else {
            self.insert_text("\t", None);
        }
    }

    pub fn insert_newline(&mut self, auto_indent: bool) {
        if self.read_only {
            return;
        }
        let edits: Vec<(usize, usize, String)> = self
            .selections
            .selections()
            .iter()
            .map(|s| {
                let mut ins = String::from("\n");
                if auto_indent {
                    let (line, col) = self.buffer.char_to_line_col(s.start());
                    let indent = self.buffer.line_indent_str(line);
                    let capped: String = indent.chars().take(col).collect();
                    ins.push_str(&capped);
                }
                (s.start(), s.end(), ins)
            })
            .collect();
        self.apply_edits_atomic(edits, None, None);
    }

    pub fn backspace(&mut self, by_word: bool) {
        if self.read_only {
            return;
        }
        let edits: Vec<(usize, usize, String)> = self
            .selections
            .selections()
            .iter()
            .filter_map(|s| {
                if !s.is_empty() {
                    Some((s.start(), s.end(), String::new()))
                } else if s.head > 0 {
                    let target = if by_word {
                        self.buffer.prev_word_boundary(s.head)
                    } else {
                        self.buffer.prev_grapheme_boundary(s.head)
                    };
                    Some((target, s.head, String::new()))
                } else {
                    None
                }
            })
            .collect();

        let mk = if edits.len() == 1 && !by_word && self.selections.primary().is_empty() {
            Some(MergeKind::DeleteBack)
        } else {
            None
        };
        self.apply_edits_atomic(edits, None, mk);
    }

    pub fn delete_forward(&mut self, by_word: bool) {
        if self.read_only {
            return;
        }
        let len = self.buffer.len_chars();
        let edits: Vec<(usize, usize, String)> = self
            .selections
            .selections()
            .iter()
            .filter_map(|s| {
                if !s.is_empty() {
                    Some((s.start(), s.end(), String::new()))
                } else if s.head < len {
                    let target = if by_word {
                        self.buffer.next_word_boundary(s.head)
                    } else {
                        self.buffer.next_grapheme_boundary(s.head)
                    };
                    Some((s.head, target, String::new()))
                } else {
                    None
                }
            })
            .collect();

        let mk = if edits.len() == 1 && !by_word && self.selections.primary().is_empty() {
            Some(MergeKind::DeleteForward)
        } else {
            None
        };
        self.apply_edits_atomic(edits, None, mk);
    }

    pub fn move_cursors(&mut self, dir: CursorMove, extend: bool, by_word: bool) {
        let len = self.buffer.len_chars();
        let max_line = self.buffer.len_lines().saturating_sub(1);

        for sel in self.selections.selections_mut() {
            let mut pref = sel.preferred_col;
            let new_head = match dir {
                CursorMove::Left => {
                    pref = None;
                    if !extend && !sel.is_empty() && !by_word {
                        sel.start()
                    } else if by_word {
                        self.buffer.prev_word_boundary(sel.head)
                    } else {
                        self.buffer.prev_grapheme_boundary(sel.head)
                    }
                }
                CursorMove::Right => {
                    pref = None;
                    if !extend && !sel.is_empty() && !by_word {
                        sel.end()
                    } else if by_word {
                        self.buffer.next_word_boundary(sel.head)
                    } else {
                        self.buffer.next_grapheme_boundary(sel.head)
                    }
                }
                CursorMove::Up => {
                    let (line, col) = self.buffer.char_to_line_col(sel.head);
                    let target_col = pref.unwrap_or(col);
                    pref = Some(target_col);
                    if line == 0 {
                        0
                    } else {
                        self.buffer.line_col_to_char(line - 1, target_col)
                    }
                }
                CursorMove::Down => {
                    let (line, col) = self.buffer.char_to_line_col(sel.head);
                    let target_col = pref.unwrap_or(col);
                    pref = Some(target_col);
                    if line >= max_line {
                        len
                    } else {
                        self.buffer.line_col_to_char(line + 1, target_col)
                    }
                }
                CursorMove::PageUp(lines) => {
                    let (line, col) = self.buffer.char_to_line_col(sel.head);
                    let target_col = pref.unwrap_or(col);
                    pref = Some(target_col);
                    self.buffer
                        .line_col_to_char(line.saturating_sub(lines), target_col)
                }
                CursorMove::PageDown(lines) => {
                    let (line, col) = self.buffer.char_to_line_col(sel.head);
                    let target_col = pref.unwrap_or(col);
                    pref = Some(target_col);
                    self.buffer
                        .line_col_to_char((line + lines).min(max_line), target_col)
                }
                CursorMove::Home => {
                    pref = None;
                    let (line, col) = self.buffer.char_to_line_col(sel.head);
                    let indent_col = self.buffer.line_indent_str(line).chars().count();
                    let target_col = if col == indent_col { 0 } else { indent_col };
                    self.buffer.line_col_to_char(line, target_col)
                }
                CursorMove::End => {
                    pref = None;
                    let (line, _) = self.buffer.char_to_line_col(sel.head);
                    self.buffer.line_end_char_no_eol(line)
                }
                CursorMove::DocStart => {
                    pref = None;
                    0
                }
                CursorMove::DocEnd => {
                    pref = None;
                    len
                }
            };

            sel.head = new_head;
            if !extend {
                sel.anchor = new_head;
            }
            sel.preferred_col = pref;
        }
        self.selections.normalize();
    }

    pub fn select_all(&mut self) {
        self.selections =
            SelectionSet::from_selection(Selection::range(0, self.buffer.len_chars()));
    }

    pub fn copy_text(&self) -> String {
        let mut parts = Vec::with_capacity(self.selections.len());
        for sel in self.selections.selections() {
            if sel.is_empty() {
                // Sublime & N++ behavior: copy whole line when nothing is selected
                let (line, _) = self.buffer.char_to_line_col(sel.head);
                let mut text = self.buffer.line_text_no_eol(line);
                text.push('\n');
                parts.push(text);
            } else {
                parts.push(self.buffer.slice_to_string(sel.start(), sel.end()));
            }
        }
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            parts.join("\n")
        }
    }

    pub fn cut_text(&mut self) -> String {
        let copied = self.copy_text();
        if self.read_only {
            return copied;
        }
        let all_empty = self.selections.selections().iter().all(|s| s.is_empty());
        if all_empty {
            self.delete_lines();
        } else {
            let edits: Vec<(usize, usize, String)> = self
                .selections
                .selections()
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| (s.start(), s.end(), String::new()))
                .collect();
            self.apply_edits_atomic(edits, None, None);
        }
        copied
    }

    pub fn paste_text(&mut self, raw: &str) {
        if self.read_only || raw.is_empty() {
            return;
        }
        let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        if self.selections.len() > 1 && lines.len() == self.selections.len() {
            // Sublime smart multi-cursor paste: 1 line per cursor
            let edits: Vec<(usize, usize, String)> = self
                .selections
                .selections()
                .iter()
                .zip(lines.iter())
                .map(|(s, line)| (s.start(), s.end(), (*line).to_string()))
                .collect();
            self.apply_edits_atomic(edits, None, None);
        } else {
            self.insert_text(&normalized, None);
        }
    }

    pub fn duplicate_lines(&mut self) {
        if self.read_only {
            return;
        }
        let mut edits = Vec::new();
        for sel in self.selections.selections() {
            if !sel.is_empty() {
                let text = self.buffer.slice_to_string(sel.start(), sel.end());
                edits.push((sel.end(), sel.end(), text));
            } else {
                let (line, _) = self.buffer.char_to_line_col(sel.head);
                let line_text = self.buffer.line_text_no_eol(line);
                let end = self.buffer.line_end_char_no_eol(line);
                edits.push((end, end, format!("\n{line_text}")));
            }
        }
        self.apply_edits_atomic(edits, None, None);
    }

    pub fn delete_lines(&mut self) {
        if self.read_only {
            return;
        }
        let mut lines_to_del: Vec<usize> = Vec::new();
        for sel in self.selections.selections() {
            let s_line = self.buffer.char_to_line_col(sel.start()).0;
            let e_line = self.buffer.char_to_line_col(sel.end()).0;
            for l in s_line..=e_line {
                lines_to_del.push(l);
            }
        }
        lines_to_del.sort_unstable();
        lines_to_del.dedup();

        // Merge contiguous line ranges
        let mut edits = Vec::new();
        let total_lines = self.buffer.len_lines();
        let mut i = 0;
        while i < lines_to_del.len() {
            let start_l = lines_to_del[i];
            let mut end_l = start_l;
            while i + 1 < lines_to_del.len() && lines_to_del[i + 1] == end_l + 1 {
                end_l += 1;
                i += 1;
            }
            let mut start_c = self.buffer.line_start_char(start_l);
            let end_c = self.buffer.line_end_char_with_eol(end_l);
            if end_l + 1 == total_lines && start_l > 0 && end_c == self.buffer.len_chars() {
                // Also remove preceding newline when deleting the very last line
                start_c = start_c.saturating_sub(1);
            }
            if end_c > start_c {
                edits.push((start_c, end_c, String::new()));
            }
            i += 1;
        }
        self.apply_edits_atomic(edits, None, None);
    }

    pub fn move_lines_up(&mut self) {
        if self.read_only {
            return;
        }
        let sel = self.selections.primary();
        let start_l = self.buffer.char_to_line_col(sel.start()).0;
        let end_l = self.buffer.char_to_line_col(sel.end()).0;
        if start_l == 0 {
            return;
        }

        let above_text = self.buffer.line_text_no_eol(start_l - 1);
        let mut block_lines = Vec::with_capacity(end_l - start_l + 1);
        for l in start_l..=end_l {
            block_lines.push(self.buffer.line_text_no_eol(l));
        }
        let range_start = self.buffer.line_start_char(start_l - 1);
        let range_end = self.buffer.line_end_char_no_eol(end_l);
        let replacement = format!("{}\n{}", block_lines.join("\n"), above_text);

        let shift = above_text.chars().count() + 1;
        let new_sel = Selection::range(
            sel.anchor.saturating_sub(shift),
            sel.head.saturating_sub(shift),
        );
        self.apply_edits_atomic(
            vec![(range_start, range_end, replacement)],
            Some(SelectionSet::from_selection(new_sel)),
            None,
        );
    }

    pub fn move_lines_down(&mut self) {
        if self.read_only {
            return;
        }
        let sel = self.selections.primary();
        let start_l = self.buffer.char_to_line_col(sel.start()).0;
        let end_l = self.buffer.char_to_line_col(sel.end()).0;
        if end_l + 1 >= self.buffer.len_lines() {
            return;
        }

        let below_text = self.buffer.line_text_no_eol(end_l + 1);
        let mut block_lines = Vec::with_capacity(end_l - start_l + 1);
        for l in start_l..=end_l {
            block_lines.push(self.buffer.line_text_no_eol(l));
        }
        let range_start = self.buffer.line_start_char(start_l);
        let range_end = self.buffer.line_end_char_no_eol(end_l + 1);
        let replacement = format!("{}\n{}", below_text, block_lines.join("\n"));

        let shift = below_text.chars().count() + 1;
        let new_sel = Selection::range(sel.anchor + shift, sel.head + shift);
        self.apply_edits_atomic(
            vec![(range_start, range_end, replacement)],
            Some(SelectionSet::from_selection(new_sel)),
            None,
        );
    }

    pub fn indent_lines(&mut self) {
        if self.read_only {
            return;
        }
        let indent = if self.insert_spaces {
            " ".repeat(self.tab_size)
        } else {
            "\t".to_string()
        };
        let mut lines = Vec::new();
        for sel in self.selections.selections() {
            let s_l = self.buffer.char_to_line_col(sel.start()).0;
            let e_l = self.buffer.char_to_line_col(sel.end()).0;
            for l in s_l..=e_l {
                lines.push(l);
            }
        }
        lines.sort_unstable();
        lines.dedup();

        let edits: Vec<(usize, usize, String)> = lines
            .into_iter()
            .map(|l| {
                let s = self.buffer.line_start_char(l);
                (s, s, indent.clone())
            })
            .collect();
        self.apply_edits_atomic(edits, None, None);
    }

    pub fn unindent_lines(&mut self) {
        if self.read_only {
            return;
        }
        let mut lines = Vec::new();
        for sel in self.selections.selections() {
            let s_l = self.buffer.char_to_line_col(sel.start()).0;
            let e_l = self.buffer.char_to_line_col(sel.end()).0;
            for l in s_l..=e_l {
                lines.push(l);
            }
        }
        lines.sort_unstable();
        lines.dedup();

        let mut edits = Vec::new();
        for l in lines {
            let text = self.buffer.line_text_no_eol(l);
            let start = self.buffer.line_start_char(l);
            if text.starts_with('\t') {
                edits.push((start, start + 1, String::new()));
            } else {
                let spaces = text
                    .chars()
                    .take(self.tab_size)
                    .take_while(|&c| c == ' ')
                    .count();
                if spaces > 0 {
                    edits.push((start, start + spaces, String::new()));
                }
            }
        }
        self.apply_edits_atomic(edits, None, None);
    }

    pub fn trim_trailing_whitespace(&mut self) -> usize {
        if self.read_only {
            return 0;
        }
        let mut edits = Vec::new();
        for line_idx in 0..self.buffer.len_lines() {
            let text = self.buffer.line_text_no_eol(line_idx);
            let trimmed_len = text.trim_end_matches([' ', '\t']).chars().count();
            let full_len = text.chars().count();
            if trimmed_len < full_len {
                let line_start = self.buffer.line_start_char(line_idx);
                edits.push((
                    line_start + trimmed_len,
                    line_start + full_len,
                    String::new(),
                ));
            }
        }
        // Shift each cursor left by the amount of whitespace removed before it
        let mut removed_before = Vec::with_capacity(edits.len() + 1);
        let mut total = 0usize;
        for (start, end, _) in &edits {
            removed_before.push(total);
            total += end - start;
        }
        removed_before.push(total);
        let remap = |pos: usize| {
            let i = edits.partition_point(|(_, end, _)| *end <= pos);
            let inside = edits
                .get(i)
                .map_or(0, |(start, _, _)| pos.saturating_sub(*start));
            pos - removed_before[i] - inside
        };
        let moved = self
            .selections
            .selections()
            .iter()
            .map(|s| {
                let mut s = *s;
                s.anchor = remap(s.anchor);
                s.head = remap(s.head);
                s
            })
            .collect();
        let new_sel = SelectionSet::from_vec(moved, self.selections.primary_index());
        self.apply_edits_atomic(edits, Some(new_sel), None)
    }

    /// Sublime `Ctrl+D`: select word under cursor, or add next matching occurrence.
    pub fn quick_add_next(&mut self) -> bool {
        let primary = self.selections.primary();
        if primary.is_empty() {
            if let Some((ws, we)) = self.buffer.word_range_at(primary.head) {
                self.selections.set_primary(Selection::range(ws, we));
                return true;
            }
            return false;
        }

        let needle = self.buffer.slice_to_string(primary.start(), primary.end());
        if needle.is_empty() {
            return false;
        }
        let is_word = needle.chars().all(TextBuffer::is_word_char);
        let opts = SearchOptions {
            case_sensitive: true,
            whole_word: is_word,
            regex: false,
            wrap_around: true,
            in_selection: false,
            preserve_case: false,
        };
        let Ok(matches) = search::find_all(&self.buffer, &needle, &opts, None) else {
            return false;
        };
        if matches.is_empty() {
            return false;
        }

        // Find first match after primary.end() (wrapping around) that isn't already selected
        let after_idx = matches
            .iter()
            .position(|m| m.start >= primary.end())
            .unwrap_or(0);
        for offset in 0..matches.len() {
            let m = matches[(after_idx + offset) % matches.len()];
            let already = self
                .selections
                .selections()
                .iter()
                .any(|s| s.start() == m.start && s.end() == m.end);
            if !already {
                self.selections.add(Selection::range(m.start, m.end));
                return true;
            }
        }
        false
    }

    /// Sublime `Ctrl+K, Ctrl+D`: skip current primary selection and jump to next occurrence.
    pub fn quick_skip_next(&mut self) -> bool {
        if self.selections.len() <= 1 {
            return self.quick_add_next();
        }
        let primary = self.selections.primary();
        let mut remaining: Vec<Selection> = self
            .selections
            .selections()
            .iter()
            .copied()
            .filter(|s| *s != primary)
            .collect();
        let needle = self.buffer.slice_to_string(primary.start(), primary.end());
        let opts = SearchOptions {
            case_sensitive: true,
            whole_word: needle.chars().all(TextBuffer::is_word_char),
            ..Default::default()
        };
        if let Ok(matches) = search::find_all(&self.buffer, &needle, &opts, None) {
            let after_idx = matches
                .iter()
                .position(|m| m.start >= primary.end())
                .unwrap_or(0);
            for offset in 0..matches.len() {
                let m = matches[(after_idx + offset) % matches.len()];
                let already = remaining
                    .iter()
                    .any(|s| s.start() == m.start && s.end() == m.end);
                if !already {
                    remaining.push(Selection::range(m.start, m.end));
                    let p = remaining.len() - 1;
                    self.selections = SelectionSet::from_vec(remaining, p);
                    return true;
                }
            }
        }
        false
    }

    /// Sublime `Alt+F3`: select all occurrences of current selection or word under cursor.
    pub fn select_all_occurrences(&mut self) -> usize {
        let primary = self.selections.primary();
        let needle = if primary.is_empty() {
            let Some((ws, we)) = self.buffer.word_range_at(primary.head) else {
                return 0;
            };
            self.buffer.slice_to_string(ws, we)
        } else {
            self.buffer.slice_to_string(primary.start(), primary.end())
        };
        if needle.is_empty() {
            return 0;
        }
        let opts = SearchOptions {
            case_sensitive: true,
            whole_word: needle.chars().all(TextBuffer::is_word_char),
            ..Default::default()
        };
        let Ok(matches) = search::find_all(&self.buffer, &needle, &opts, None) else {
            return 0;
        };
        self.select_matches(&matches)
    }

    pub fn select_matches(&mut self, matches: &[SearchMatch]) -> usize {
        if matches.is_empty() {
            return 0;
        }
        let sels: Vec<Selection> = matches
            .iter()
            .take(5000)
            .map(|m| Selection::range(m.start, m.end))
            .collect();
        let count = sels.len();
        self.selections = SelectionSet::from_vec(sels, 0);
        count
    }

    pub fn go_to_line_col(&mut self, line_1based: usize, col_1based: Option<usize>) {
        if self.loading.is_some() {
            self.pending_goto = Some((line_1based, col_1based));
            return;
        }
        let line_0 = line_1based.saturating_sub(1);
        let col_0 = col_1based.unwrap_or(1).saturating_sub(1);
        let pos = self.buffer.line_col_to_char(line_0, col_0);
        self.selections = SelectionSet::single(pos);
    }

    pub fn undo(&mut self) -> bool {
        if let Some(restored) = self.history.undo(&mut self.buffer) {
            self.selections = restored;
            self.selections.clamp(self.buffer.len_chars());
            self.bump_edit(0);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(restored) = self.history.redo(&mut self.buffer) {
            self.selections = restored;
            self.selections.clamp(self.buffer.len_chars());
            self.bump_edit(0);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_multi_cursor_edit_and_single_undo() {
        let settings = Settings::default();
        let mut doc = Document::new_untitled(1, &settings, "base16-ocean.dark");
        doc.buffer = TextBuffer::from_str("foo = 1\nfoo = 2\nfoo = 3");
        doc.selections = SelectionSet::single(0);

        // Ctrl+D selects "foo", then adds second and third "foo"
        assert!(doc.quick_add_next());
        assert!(doc.quick_add_next());
        assert!(doc.quick_add_next());
        assert_eq!(doc.selections.len(), 3);

        doc.insert_text("bar", None);
        assert_eq!(doc.buffer.to_string_full(), "bar = 1\nbar = 2\nbar = 3");

        // Single undo restores all 3 occurrences!
        assert!(doc.undo());
        assert_eq!(doc.buffer.to_string_full(), "foo = 1\nfoo = 2\nfoo = 3");
    }

    #[test]
    fn test_line_operations() {
        let settings = Settings::default();
        let mut doc = Document::new_untitled(1, &settings, "base16-ocean.dark");
        doc.buffer = TextBuffer::from_str("alpha  \nbeta\t\ngamma");
        doc.selections = SelectionSet::single(0);

        doc.duplicate_lines();
        assert_eq!(
            doc.buffer.to_string_full(),
            "alpha  \nalpha  \nbeta\t\ngamma"
        );

        doc.trim_trailing_whitespace();
        assert_eq!(doc.buffer.to_string_full(), "alpha\nalpha\nbeta\ngamma");

        doc.selections = SelectionSet::single(doc.buffer.line_col_to_char(2, 0));
        doc.move_lines_up();
        assert_eq!(doc.buffer.to_string_full(), "alpha\nbeta\nalpha\ngamma");
    }
}
