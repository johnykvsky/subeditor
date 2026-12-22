use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use ropey::Rope;

use crate::async_io::{
    load_file_streaming, save_rope_streaming, AsyncLoadKind, LoadFailure, LoadedFilePayload,
    SavedFileMeta,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::TextBuffer;
use crate::cells::{end_vcol, visual_col_to_char_col, Cells};
use crate::config::Settings;
use crate::encoding::{can_encode, EncodingId, LineEnding};
use crate::history::{EditDelta, EditOp, MergeKind, Transaction, UndoHistory};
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
    LineStart,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

/// How many recent edits `Document::edits_since` can replay.
const EDIT_JOURNAL_LEN: usize = 64;

/// Why a save did not start or did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// The buffer has no file yet; ask the user for a path.
    NeedsSaveAs,
    /// A save of this buffer is already running; this one runs once it finishes.
    Queued,
    /// Refused before writing: read-only, still loading, or a confirmation is needed.
    Refused(String),
    /// Writing to disk failed.
    Io(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::NeedsSaveAs => f.write_str("File has no path yet (use Save As)"),
            SaveError::Queued => f.write_str("Save queued (previous save still in progress)"),
            SaveError::Refused(m) | SaveError::Io(m) => f.write_str(m),
        }
    }
}

impl From<SaveError> for String {
    fn from(e: SaveError) -> Self {
        e.to_string()
    }
}

/// What a save writes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveTarget {
    /// The document's own file, in its current encoding.
    Current,
    /// A new path chosen by the user; the document moves there on success.
    As(PathBuf),
    /// The document's own file, re-encoded; the encoding is adopted on success.
    WithEncoding(EncodingId),
}

/// Identifies one save and carries what is needed to record its outcome.
#[derive(Debug, Clone)]
pub struct SaveTicket {
    pub save_id: u64,
    pub path: PathBuf,
    /// Undo state being written, so edits made meanwhile stay unsaved.
    pub state_id: u64,
    pub encoding: EncodingId,
    pub line_ending: LineEnding,
    pub is_save_as: bool,
}

/// A prepared save: an $O(1)$ snapshot of the text plus its ticket.
pub struct SaveJob {
    pub rope: Rope,
    pub ticket: SaveTicket,
}

impl SaveJob {
    /// Write the snapshot to disk (blocking).
    pub fn write(&self) -> Result<SavedFileMeta, String> {
        save_rope_streaming(
            &self.rope,
            &self.ticket.path,
            self.ticket.encoding,
            self.ticket.line_ending,
        )
    }
}

/// Decode `path` on the calling thread with the same pipeline background loads use.
pub(crate) fn load_blocking(
    path: &Path,
    forced_encoding: Option<EncodingId>,
    settings: &Settings,
) -> Result<LoadedFilePayload, LoadFailure> {
    load_file_streaming(
        path,
        forced_encoding,
        settings.fallback_encoding_id(),
        settings.default_line_ending_id(),
        settings.large_file_threshold_mb,
        settings.detect_indentation,
        &AtomicBool::new(false),
        |_, _| {},
    )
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
    /// Some bytes of the file couldn't be decoded and show as U+FFFD; writing the text back
    /// would replace the original bytes.
    pub decode_lossy: bool,
    /// `version` at which a save over the undecodable bytes was refused once.
    decode_lossy_warned: Option<u64>,
    /// Disk mtime already reported by `check_external_change`.
    noticed_mtime: Option<SystemTime>,
    /// Encoding the user picked for this file; reloads use it instead of detecting again.
    pub chosen_encoding: Option<EncodingId>,
    /// The file on disk mixes line ending styles; saving writes `line_ending` everywhere.
    pub mixed_line_endings: bool,
    /// When the file was first seen missing from disk.
    missing_since: Option<Instant>,
    /// The missing file has been reported, once per disappearance.
    missing_reported: bool,
    /// Undo state that was unmodified when the file went missing. If the file comes back while
    /// still at that state, the document counts as unmodified again.
    clean_when_missing: Option<u64>,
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
    /// Recent edits as `(version after, deltas)`, for remapping stored positions.
    edit_journal: VecDeque<(u64, Vec<EditDelta>)>,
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
            decode_lossy: false,
            decode_lossy_warned: None,
            noticed_mtime: None,
            chosen_encoding: None,
            mixed_line_endings: false,
            missing_since: None,
            missing_reported: false,
            clean_when_missing: None,
            wrap_index: RefCell::default(),
            scroll_y: 0.0,
            scroll_x: 0.0,
            version: 0,
            loading: None,
            saving: None,
            save_queued: false,
            pending_goto: None,
            edit_journal: VecDeque::new(),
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

    /// Open `path` on the calling thread.
    pub fn open_from_path(
        id: u64,
        path: PathBuf,
        settings: &Settings,
        syntax_mgr: &SyntaxManager,
        theme_syntax_name: &str,
    ) -> io::Result<Self> {
        Self::open_with_encoding(id, path, None, settings, syntax_mgr, theme_syntax_name)
    }

    /// Like `open_from_path`, decoding as `encoding` when the user has chosen one.
    pub(crate) fn open_with_encoding(
        id: u64,
        path: PathBuf,
        encoding: Option<EncodingId>,
        settings: &Settings,
        syntax_mgr: &SyntaxManager,
        theme_syntax_name: &str,
    ) -> io::Result<Self> {
        let payload = load_blocking(&path, encoding, settings).map_err(io::Error::from)?;
        let syntax = Self::initial_syntax(settings, syntax_mgr, Some(&path), &payload);
        let mut doc = Self::new_untitled(id, settings, theme_syntax_name);
        doc.file_path = Some(path);
        doc.chosen_encoding = encoding;
        doc.apply_load(payload, AsyncLoadKind::InitialOpen, settings);
        doc.set_syntax(syntax, theme_syntax_name);
        Ok(doc)
    }

    /// Syntax for newly opened text: plain for large files or when highlighting is off.
    pub fn initial_syntax(
        settings: &Settings,
        syntax_mgr: &SyntaxManager,
        path: Option<&Path>,
        payload: &LoadedFilePayload,
    ) -> String {
        if is_large_size(settings, payload.disk_size_bytes) || !settings.syntax_highlighting {
            "Plain Text".to_string()
        } else {
            syntax_mgr.detect_syntax(path, &payload.head_sample)
        }
    }

    /// Install freshly decoded file contents and return a status message. A reload keeps the
    /// cursor line and is one undoable step; an open or re-decode starts a fresh history.
    pub fn apply_load(
        &mut self,
        p: LoadedFilePayload,
        kind: AsyncLoadKind,
        settings: &Settings,
    ) -> String {
        let is_large = is_large_size(settings, p.disk_size_bytes);
        let is_initial = kind == AsyncLoadKind::InitialOpen;
        let prev_pos = self.buffer.char_to_line_col(self.selections.primary().head);

        if kind == AsyncLoadKind::Reload {
            self.replace_with_disk_content(p.buffer);
        } else {
            self.buffer = p.buffer;
            self.history.clear();
        }
        self.encoding = p.encoding;
        if let AsyncLoadKind::ReopenWithEncoding(enc) = kind {
            self.chosen_encoding = Some(enc);
        }
        self.line_ending = p.line_ending;
        self.mixed_line_endings = p.mixed_line_endings;
        self.forget_missing();
        self.decode_lossy = p.had_decode_errors;
        self.decode_lossy_warned = None;
        self.disk_size_bytes = p.disk_size_bytes;
        self.last_mtime = p.mtime;
        self.externally_modified = false;
        self.is_large_file = is_large;
        if is_large {
            self.word_wrap = false;
        } else if is_initial {
            self.word_wrap = settings.word_wrap;
        }
        if is_initial && settings.detect_indentation && !is_large {
            if let Some((spaces, size)) = p.detected_indent {
                self.insert_spaces = spaces;
                self.tab_size = size;
            }
        }
        self.syntax_cache.invalidate_from(0);
        self.wrap_index.get_mut().invalidate_from(0);
        self.version += 1;

        let pos = if let Some((line, col)) = self.pending_goto.take() {
            self.buffer
                .line_col_to_char(line.saturating_sub(1), col.unwrap_or(1).saturating_sub(1))
        } else if is_initial {
            0
        } else {
            self.buffer.line_col_to_char(prev_pos.0, prev_pos.1)
        };
        self.selections = SelectionSet::single(pos);

        let enc = p.encoding.short_name();
        match kind {
            AsyncLoadKind::InitialOpen => self.opened_message(),
            AsyncLoadKind::Reload if p.had_decode_errors => {
                format!("Reloaded ({enc}, contains undecodable bytes)")
            }
            AsyncLoadKind::Reload => format!("Reloaded ({enc})"),
            AsyncLoadKind::ReopenWithEncoding(_) if p.had_decode_errors => {
                format!("Reopened as {enc} (contains replacement characters)")
            }
            AsyncLoadKind::ReopenWithEncoding(_) => format!("Reopened as {enc}"),
        }
    }

    /// Status line after opening this file.
    pub fn opened_message(&self) -> String {
        let enc = self.encoding.short_name();
        if self.decode_lossy {
            return format!(
                "Opened {} ({enc}): some bytes couldn't be decoded and show as \u{FFFD}",
                self.display_title()
            );
        }
        let eol = self.line_ending.display_name();
        format!(
            "Opened {} ({enc}, {eol}{}){}",
            self.display_title(),
            if self.is_large_file {
                ", Large File Mode"
            } else {
                ""
            },
            if self.mixed_line_endings {
                format!(": mixed line endings, saving converts them all to {eol}")
            } else {
                String::new()
            }
        )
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

    /// Encoding name for the status bar, flagged when the file had undecodable bytes.
    pub fn encoding_label(&self) -> String {
        if self.decode_lossy {
            format!("{} \u{26A0}", self.encoding.short_name())
        } else {
            self.encoding.short_name().to_string()
        }
    }

    /// Line ending name for the status bar, flagged when the file mixes several.
    pub fn line_ending_label(&self) -> String {
        if self.mixed_line_endings {
            format!("{} \u{26A0}", self.line_ending.display_name())
        } else {
            self.line_ending.display_name().to_string()
        }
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
        settings: &Settings,
    ) -> Result<String, String> {
        let Some(path) = self.file_path.clone() else {
            self.encoding = enc;
            return Ok(format!("Encoding set to {}", enc.display_name()));
        };
        let payload = load_blocking(&path, Some(enc), settings)
            .map_err(|e| format!("Failed to read file: {}", io::Error::from(e)))?;
        Ok(self.apply_load(payload, AsyncLoadKind::ReopenWithEncoding(enc), settings))
    }

    /// Reload file from disk, in the encoding the user chose or else the detected one.
    pub fn reload_from_disk(&mut self, settings: &Settings) -> Result<String, String> {
        let Some(path) = self.file_path.clone() else {
            return Err("Buffer has no file on disk".into());
        };
        let payload = load_blocking(&path, self.chosen_encoding, settings)
            .map_err(|e| format!("Failed to reload: {}", io::Error::from(e)))?;
        Ok(self.apply_load(payload, AsyncLoadKind::Reload, settings))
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
        self.note_disk_mtime(mtime)
    }

    /// Record the file's current modification time; `true` the first time it differs from what
    /// we loaded or saved.
    pub fn note_disk_mtime(&mut self, mtime: SystemTime) -> bool {
        if let Some(prev) = self.last_mtime {
            if mtime != prev && self.noticed_mtime != Some(mtime) {
                self.noticed_mtime = Some(mtime);
                self.externally_modified = true;
                return true;
            }
        }
        false
    }

    /// Record whether the file still exists (`None`: it doesn't) and when it was modified;
    /// `true` when there is something new to tell the user. A file has to stay missing for a
    /// moment, since many programs replace files by deleting and recreating them. The text of a
    /// deleted file then exists only here, so the document becomes modified.
    pub fn note_disk_state(&mut self, mtime: Option<SystemTime>) -> bool {
        const MISSING_GRACE: Duration = Duration::from_secs(1);
        if let Some(mtime) = mtime {
            if self.clean_when_missing == Some(self.history.current_state_id()) {
                self.history.mark_saved();
            }
            self.forget_missing();
            return self.note_disk_mtime(mtime);
        }
        // No known mtime: a new file that was never written
        if self.last_mtime.is_none() || self.missing_reported {
            return false;
        }
        let since = *self.missing_since.get_or_insert_with(Instant::now);
        if since.elapsed() < MISSING_GRACE {
            return false;
        }
        self.missing_reported = true;
        if !self.is_dirty() {
            self.clean_when_missing = Some(self.history.current_state_id());
            self.history.mark_dirty_always();
        }
        true
    }

    /// The file was reported missing and hasn't been saved or seen since.
    pub fn is_missing_on_disk(&self) -> bool {
        self.missing_reported
    }

    fn forget_missing(&mut self) {
        self.missing_since = None;
        self.missing_reported = false;
        self.clean_when_missing = None;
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

    /// Refuse the first save that would write `U+FFFD` over bytes that couldn't be decoded when the
    /// file was read. Saving again with the same text confirms.
    fn confirm_decode_loss(&mut self) -> Result<(), String> {
        if !self.decode_lossy || self.decode_lossy_warned == Some(self.version) {
            return Ok(());
        }
        self.decode_lossy_warned = Some(self.version);
        // The U+FFFD placeholders may be all the target encoding lacks; one warning covers that
        let enc = self.encoding;
        if self
            .buffer
            .rope()
            .chunks()
            .all(|c| can_encode(&c.replace('\u{FFFD}', ""), enc))
        {
            self.lossy_warned = Some((enc, self.version));
        }
        Err(format!(
            "Not saved: this file has bytes that aren't valid {} and would be replaced by \u{FFFD}. \
             Reopen with the right encoding, or save again to replace them",
            self.encoding.short_name()
        ))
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

    /// Check that a save may run, optionally trim whitespace, and snapshot the text in $O(1)$.
    /// The document counts as saving until `finish_save` records the outcome.
    pub fn prepare_save(
        &mut self,
        target: &SaveTarget,
        trim_trailing: bool,
        save_id: u64,
    ) -> Result<SaveJob, SaveError> {
        if self.loading.is_some() {
            return Err(SaveError::Refused("File is still loading".into()));
        }
        let (path, encoding, is_save_as) = match target {
            SaveTarget::As(p) => (p.clone(), self.encoding, true),
            SaveTarget::Current | SaveTarget::WithEncoding(_) => {
                if self.read_only {
                    return Err(SaveError::Refused("Buffer is read-only".into()));
                }
                let Some(path) = self.file_path.clone() else {
                    return Err(SaveError::NeedsSaveAs);
                };
                let enc = match target {
                    SaveTarget::WithEncoding(e) => *e,
                    _ => self.encoding,
                };
                (path, enc, false)
            }
        };
        if self.saving.is_some() {
            if *target == SaveTarget::Current {
                self.save_queued = true;
                return Err(SaveError::Queued);
            }
            return Err(SaveError::Refused(
                "Another save of this file is still in progress".into(),
            ));
        }
        if !is_save_as {
            self.confirm_overwrite().map_err(SaveError::Refused)?;
        }
        // Writing elsewhere leaves the original bytes intact
        if self.file_path.as_ref() == Some(&path) {
            self.confirm_decode_loss().map_err(SaveError::Refused)?;
        }
        self.confirm_lossy(encoding).map_err(SaveError::Refused)?;
        if trim_trailing {
            self.trim_trailing_whitespace();
        }
        let state_id = self.history.begin_async_save();
        self.saving = Some(save_id);
        Ok(SaveJob {
            rope: self.buffer.rope().clone(),
            ticket: SaveTicket {
                save_id,
                path,
                state_id,
                encoding,
                line_ending: self.line_ending,
                is_save_as,
            },
        })
    }

    /// Record the outcome of a save started by `prepare_save`.
    pub fn finish_save(
        &mut self,
        t: &SaveTicket,
        result: Result<SavedFileMeta, String>,
    ) -> Result<String, SaveError> {
        if self.saving == Some(t.save_id) {
            self.saving = None;
        }
        match result {
            Ok(meta) => {
                self.history.complete_async_save(t.state_id);
                if self.line_ending != t.line_ending {
                    // Changed while the save was running: the file still has the old one
                    self.history.mark_dirty_always();
                }
                if self.encoding != t.encoding {
                    self.chosen_encoding = Some(t.encoding);
                }
                self.encoding = t.encoding;
                let converted_eol = std::mem::take(&mut self.mixed_line_endings);
                self.forget_missing();
                self.disk_size_bytes = meta.bytes_written;
                self.last_mtime = meta.mtime;
                self.externally_modified = false;
                // The file on disk now holds exactly this text
                self.decode_lossy = false;
                if t.is_save_as {
                    self.file_path = Some(t.path.clone());
                    self.title_override = None;
                    self.read_only = false;
                }
                Ok(if meta.had_unrepresentable {
                    format!(
                        "Saved as {} (warning: some chars were unrepresentable)",
                        t.encoding.short_name()
                    )
                } else {
                    format!(
                        "Saved ({}, {}{})",
                        t.encoding.short_name(),
                        t.line_ending.display_name(),
                        if converted_eol {
                            ", mixed line endings converted"
                        } else {
                            ""
                        }
                    )
                })
            }
            Err(e) => {
                self.history.clear_pending_async_save(t.state_id);
                Err(SaveError::Io(e))
            }
        }
    }

    /// Save on the calling thread.
    pub fn save_blocking(
        &mut self,
        target: SaveTarget,
        trim_trailing: bool,
    ) -> Result<String, SaveError> {
        let job = self.prepare_save(&target, trim_trailing, 0)?;
        let result = job.write();
        self.finish_save(&job.ticket, result)
    }

    pub fn save(&mut self, trim_trailing: bool) -> Result<String, SaveError> {
        self.save_blocking(SaveTarget::Current, trim_trailing)
    }

    /// Save with a specific encoding (Sublime's "Save with Encoding"). An untitled buffer just
    /// adopts the encoding for its first save.
    pub fn save_with_encoding(
        &mut self,
        enc: EncodingId,
        trim_trailing: bool,
    ) -> Result<String, SaveError> {
        if let Some(msg) = self.set_encoding_if_untitled(enc) {
            return Ok(msg);
        }
        self.save_blocking(SaveTarget::WithEncoding(enc), trim_trailing)
    }

    /// For an untitled, editable buffer: adopt `enc` for the first save and return a status.
    pub fn set_encoding_if_untitled(&mut self, enc: EncodingId) -> Option<String> {
        if self.read_only || self.file_path.is_some() {
            return None;
        }
        self.encoding = enc;
        self.history.mark_dirty_always();
        Some(format!(
            "Encoding set to {} (save file to write)",
            enc.short_name()
        ))
    }

    pub fn set_line_ending(&mut self, eol: LineEnding) {
        // Choosing the main one of several mixed line endings converts the others
        if self.line_ending != eol || self.mixed_line_endings {
            self.line_ending = eol;
            self.mixed_line_endings = false;
            self.history.mark_dirty_always();
        }
    }

    /// Invalidate caches from the first changed line, bump `version`, and journal the edits.
    fn bump_edit(&mut self, deltas: Vec<EditDelta>) {
        // Text before the smallest start is untouched, so its line is still valid after the edit
        let earliest = deltas.iter().map(|d| d.start).min().unwrap_or(0);
        let earliest_line = self.buffer.char_to_line_col(earliest).0;
        self.syntax_cache.invalidate_from(earliest_line);
        self.wrap_index.get_mut().invalidate_from(earliest_line);
        self.version += 1;
        self.edit_journal.push_back((self.version, deltas));
        if self.edit_journal.len() > EDIT_JOURNAL_LEN {
            self.edit_journal.pop_front();
        }
    }

    /// The edits applied since `version`, in order, or `None` when they are no longer known
    /// (too old, or the text was replaced wholesale, e.g. by a reload).
    pub fn edits_since(&self, version: u64) -> Option<Vec<EditDelta>> {
        if version > self.version {
            return None;
        }
        let needed = usize::try_from(self.version - version).ok()?;
        if needed > self.edit_journal.len() {
            return None;
        }
        let recent = self
            .edit_journal
            .iter()
            .skip(self.edit_journal.len() - needed);
        let mut out = Vec::new();
        for (expect, (v, deltas)) in (version + 1..).zip(recent) {
            // A gap means the text changed without a journaled edit (e.g. a reload)
            if *v != expect {
                return None;
            }
            out.extend_from_slice(deltas);
        }
        Some(out)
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
        let len = self.buffer.len_chars();
        edits.sort_by_key(|(s, e, _)| (*s, *e));

        // Merge overlapping ranges (e.g. word deletes from neighbouring carets reaching into each
        // other) so no text is removed twice
        let mut merged: Vec<(usize, usize, String)> = Vec::with_capacity(edits.len());
        for (start, end, replacement) in edits {
            let start = start.min(len);
            let end = end.clamp(start, len);
            if let Some(last) = merged.last_mut() {
                if start < last.1 {
                    last.1 = last.1.max(end);
                    last.2.push_str(&replacement);
                    continue;
                }
            }
            merged.push((start, end, replacement));
        }

        let mut ops = Vec::with_capacity(merged.len());
        let mut deltas = Vec::with_capacity(merged.len());
        let mut resulting_carets = Vec::with_capacity(merged.len());

        // Apply in reverse order so earlier indices remain valid
        for (start, end, replacement) in merged.into_iter().rev() {
            let removed = self.buffer.remove(start, end);
            if !replacement.is_empty() {
                self.buffer.insert(start, &replacement);
            }
            let ins_len = replacement.chars().count();
            resulting_carets.push((start, end - start, ins_len));
            deltas.push(EditDelta {
                start,
                removed: end - start,
                inserted: ins_len,
            });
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
        self.bump_edit(deltas);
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

    /// Delete from each caret back to the start of its line (Cmd+Backspace on macOS).
    /// A caret already at the line start deletes the preceding line break.
    pub fn backspace_to_line_start(&mut self) {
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
                    let (line, _) = self.buffer.char_to_line_col(s.head);
                    let line_start = self.buffer.line_start_char(line);
                    let target = if s.head > line_start {
                        line_start
                    } else {
                        self.buffer.prev_grapheme_boundary(s.head)
                    };
                    Some((target, s.head, String::new()))
                } else {
                    None
                }
            })
            .collect();
        self.apply_edits_atomic(edits, None, None);
    }

    /// Delete from each caret to the end of its line (Cmd+Delete on macOS).
    /// A caret already at the line end deletes the following line break.
    pub fn delete_to_line_end(&mut self) {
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
                    let (line, _) = self.buffer.char_to_line_col(s.head);
                    let line_end = self.buffer.line_end_char_no_eol(line);
                    let target = if line_end > s.head {
                        line_end
                    } else {
                        self.buffer.next_grapheme_boundary(s.head)
                    };
                    Some((s.head, target, String::new()))
                } else {
                    None
                }
            })
            .collect();
        self.apply_edits_atomic(edits, None, None);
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

        // With word wrap, vertical moves go by the rows on screen. Until the text has been laid out
        // once there are none, and they go by lines.
        let vertical = matches!(
            dir,
            CursorMove::Up | CursorMove::Down | CursorMove::PageUp(_) | CursorMove::PageDown(_)
        );
        let wrap = self.wrap_index.get_mut();
        let wrapped = vertical && self.word_wrap && wrap.cols() > 0;
        if wrapped {
            wrap.update(self.buffer.rope(), wrap.cols(), self.tab_size);
        }

        for sel in self.selections.selections_mut() {
            if wrapped {
                let (head, vcol) = move_by_rows(&self.buffer, wrap, self.tab_size, sel, dir);
                sel.head = head;
                if !extend {
                    sel.anchor = head;
                }
                sel.preferred_col = Some(vcol);
                continue;
            }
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
                CursorMove::LineStart => {
                    pref = None;
                    let (line, _) = self.buffer.char_to_line_col(sel.head);
                    self.buffer.line_start_char(line)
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
        let mut duplicated_line = None;
        for sel in self.selections.selections() {
            if !sel.is_empty() {
                let text = self.buffer.slice_to_string(sel.start(), sel.end());
                edits.push((sel.end(), sel.end(), text));
            } else {
                let (line, _) = self.buffer.char_to_line_col(sel.head);
                // Several carets on one line duplicate it once (selections are sorted)
                if duplicated_line.replace(line) == Some(line) {
                    continue;
                }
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
        self.move_lines(true);
    }

    pub fn move_lines_down(&mut self) {
        self.move_lines(false);
    }

    /// Move the lines touched by any selection past the line above (`up`) or below them, as one
    /// undoable step. Neighbouring lines move as one block; a block already at the edge stays.
    fn move_lines(&mut self, up: bool) {
        if self.read_only {
            return;
        }
        let line_of = |pos: usize| self.buffer.char_to_line_col(pos).0;
        // `(first, last)` lines, in order because selections are sorted
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        for sel in self.selections.selections() {
            let (first, last) = (line_of(sel.start()), line_of(sel.end()));
            match blocks.last_mut() {
                Some(b) if first <= b.1 + 1 => b.1 = b.1.max(last),
                _ => blocks.push((first, last)),
            }
        }
        let total_lines = self.buffer.len_lines();
        let stuck = |&(first, last): &(usize, usize)| {
            if up {
                first == 0
            } else {
                last + 1 >= total_lines
            }
        };
        blocks.retain(|b| !stuck(b));
        if blocks.is_empty() {
            return;
        }

        let mut edits = Vec::with_capacity(blocks.len());
        let mut shifts = Vec::with_capacity(blocks.len());
        for &(first, last) in &blocks {
            let other = if up { first - 1 } else { last + 1 };
            let other_text = self.buffer.line_text_no_eol(other);
            let block = self.buffer.slice_to_string(
                self.buffer.line_start_char(first),
                self.buffer.line_end_char_no_eol(last),
            );
            shifts.push(other_text.chars().count() + 1);
            edits.push((
                self.buffer.line_start_char(first.min(other)),
                self.buffer.line_end_char_no_eol(last.max(other)),
                if up {
                    format!("{block}\n{other_text}")
                } else {
                    format!("{other_text}\n{block}")
                },
            ));
        }

        // Every edit keeps the length of the text, so a selection only shifts with its own block
        let moved = self
            .selections
            .selections()
            .iter()
            .map(|sel| {
                let line = line_of(sel.start());
                let block = blocks.iter().position(|b| (b.0..=b.1).contains(&line));
                let shift = block.map_or(0, |i| shifts[i]);
                let map = |pos: usize| if up { pos - shift } else { pos + shift };
                Selection::range(map(sel.anchor), map(sel.head))
            })
            .collect();
        let after = SelectionSet::from_vec(moved, self.selections.primary_index());
        self.apply_edits_atomic(edits, Some(after), None);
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
        if self.read_only {
            return false;
        }
        let Some((restored, deltas)) = self.history.undo(&mut self.buffer) else {
            return false;
        };
        self.selections = restored;
        self.selections.clamp(self.buffer.len_chars());
        self.bump_edit(deltas);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let Some((restored, deltas)) = self.history.redo(&mut self.buffer) else {
            return false;
        };
        self.selections = restored;
        self.selections.clamp(self.buffer.len_chars());
        self.bump_edit(deltas);
        true
    }
}

/// Move a caret vertically by wrapped rows. Returns its new position and the screen column to aim
/// for on further vertical moves.
fn move_by_rows(
    buffer: &TextBuffer,
    wrap: &WrapIndex,
    tab_size: usize,
    sel: &Selection,
    dir: CursorMove,
) -> (usize, usize) {
    let row_text = |line: usize, segment: usize| {
        let len = buffer.line_len_chars_no_eol(line);
        let (start, end) = wrap.segment_cols(line, segment, len);
        (start, buffer.line_slice_chars(line, start, end - start))
    };
    let (line, col) = buffer.char_to_line_col(sel.head);
    let row = wrap.row_of(line, col);
    let vcol = sel.preferred_col.unwrap_or_else(|| {
        let (start, text) = row_text(line, wrap.line_at_row(row).1);
        let before: String = text.chars().take(col - start).collect();
        end_vcol(&before, 0, tab_size)
    });

    let last_row = wrap.total_rows().saturating_sub(1);
    let target = match dir {
        CursorMove::Up if row == 0 => return (0, vcol),
        CursorMove::Down if row >= last_row => return (buffer.len_chars(), vcol),
        CursorMove::Up => row - 1,
        CursorMove::Down => row + 1,
        CursorMove::PageUp(rows) => row.saturating_sub(rows),
        CursorMove::PageDown(rows) => (row + rows).min(last_row),
        _ => return (sel.head, vcol),
    };
    let (line, segment) = wrap.line_at_row(target);
    let (start, text) = row_text(line, segment);
    let mut in_row = visual_col_to_char_col(&text, vcol, tab_size);
    if segment > 0 && in_row == 0 {
        // The very start of a continuation row is where the row above ends, and the caret is
        // shown there: use the first position that is on this row
        in_row = Cells::new(&text, 0, tab_size)
            .next()
            .map_or(0, |c| c.char_len);
    }
    (buffer.line_col_to_char(line, start + in_row), vcol)
}

fn is_large_size(settings: &Settings, size_bytes: u64) -> bool {
    let threshold = settings.large_file_threshold_mb.saturating_mul(1024 * 1024);
    threshold > 0 && size_bytes >= threshold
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

    #[test]
    fn test_line_start_and_line_delete() {
        let settings = Settings::default();
        let mut doc = Document::new_untitled(1, &settings, "base16-ocean.dark");
        doc.buffer = TextBuffer::from_str("  abc\ndef\nghi");
        doc.selections = SelectionSet::single(doc.buffer.line_col_to_char(0, 4));

        // LineStart ignores indentation (unlike Home, which stops at the indent)
        doc.move_cursors(CursorMove::LineStart, false, false);
        assert_eq!(doc.selections.primary().head, 0);

        // Backspace to line start removes the indentation and text before the caret
        doc.selections = SelectionSet::single(doc.buffer.line_col_to_char(0, 4));
        doc.backspace_to_line_start();
        assert_eq!(doc.buffer.to_string_full(), "c\ndef\nghi");

        // At the line start it joins with the previous line
        doc.selections = SelectionSet::single(doc.buffer.line_col_to_char(1, 0));
        doc.backspace_to_line_start();
        assert_eq!(doc.buffer.to_string_full(), "cdef\nghi");

        // Delete to line end removes the remaining line text
        doc.selections = SelectionSet::single(doc.buffer.line_col_to_char(0, 1));
        doc.delete_to_line_end();
        assert_eq!(doc.buffer.to_string_full(), "c\nghi");

        // At the line end it deletes the line break
        doc.selections = SelectionSet::single(doc.buffer.line_col_to_char(0, 1));
        doc.delete_to_line_end();
        assert_eq!(doc.buffer.to_string_full(), "cghi");
    }
}
