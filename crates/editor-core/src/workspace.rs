use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::async_io::{
    self, AsyncEvent, AsyncLoadKind, AsyncSink, BackgroundSearchWorker, FindSearchJob, LoadFailure,
    LoadedFilePayload, SmartHighlightJob,
};
use crate::buffer::TextBuffer;
use crate::config::{
    config_dir, ensure_and_load_settings, fuzzy_match, user_keymap_path, user_settings_path,
    Command, KeyStroke, Keymap, Settings, DEFAULT_SETTINGS_JSON,
};
use crate::document::{CursorMove, Document, LoadingState};
use crate::encoding::{decode_bytes, detect_encoding, EncodingId, LineEnding};
use crate::search::{self, SearchMatch, SearchOptions};
use crate::selection::{Selection, SelectionSet};
use crate::session;
use crate::syntax::{SyntaxManager, UiTheme};

/// Files at or above this size are opened / reloaded / reopened on a background thread.
pub const ASYNC_LOAD_MIN_BYTES: u64 = 256 * 1024;

/// Documents with at least this many bytes use the background search worker.
const ASYNC_SMART_MIN_BYTES: usize = 256 * 1024;

/// Minimal text input state used by Find, Replace, Command Palette, and Go to Line.
#[derive(Debug, Clone, Default)]
pub struct MiniInput {
    pub text: String,
    pub cursor: usize, // char index
    pub anchor: usize, // char index
}

impl MiniInput {
    pub fn set_text(&mut self, s: String) {
        let len = s.chars().count();
        self.text = s;
        self.cursor = len;
        self.anchor = len;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.chars().count();
    }

    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    fn char_to_byte(&self, idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(idx)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    pub fn selection_range(&self) -> (usize, usize) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }

    pub fn selected_text(&self) -> String {
        let (s, e) = self.selection_range();
        if s == e {
            return String::new();
        }
        let bs = self.char_to_byte(s);
        let be = self.char_to_byte(e);
        self.text[bs..be].to_string()
    }

    pub fn insert(&mut self, s: &str) {
        let (start, end) = self.selection_range();
        let bs = self.char_to_byte(start);
        let be = self.char_to_byte(end);
        self.text.replace_range(bs..be, s);
        let new_pos = start + s.chars().count();
        self.cursor = new_pos;
        self.anchor = new_pos;
    }

    pub fn backspace(&mut self) {
        let (start, end) = self.selection_range();
        if start != end {
            self.insert("");
        } else if self.cursor > 0 {
            let bs = self.char_to_byte(self.cursor - 1);
            let be = self.char_to_byte(self.cursor);
            self.text.replace_range(bs..be, "");
            self.cursor -= 1;
            self.anchor = self.cursor;
        }
    }

    pub fn delete(&mut self) {
        let (start, end) = self.selection_range();
        if start != end {
            self.insert("");
        } else if self.cursor < self.char_len() {
            let bs = self.char_to_byte(self.cursor);
            let be = self.char_to_byte(self.cursor + 1);
            self.text.replace_range(bs..be, "");
        }
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend && self.anchor != self.cursor {
            let (s, _) = self.selection_range();
            self.cursor = s;
            self.anchor = s;
        } else if self.cursor > 0 {
            self.cursor -= 1;
            if !extend {
                self.anchor = self.cursor;
            }
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend && self.anchor != self.cursor {
            let (_, e) = self.selection_range();
            self.cursor = e;
            self.anchor = e;
        } else if self.cursor < self.char_len() {
            self.cursor += 1;
            if !extend {
                self.anchor = self.cursor;
            }
        }
    }

    pub fn move_home(&mut self, extend: bool) {
        self.cursor = 0;
        if !extend {
            self.anchor = 0;
        }
    }

    pub fn move_end(&mut self, extend: bool) {
        self.cursor = self.char_len();
        if !extend {
            self.anchor = self.cursor;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindFocus {
    FindInput,
    ReplaceInput,
}

#[derive(Debug, Clone)]
pub struct FindPanelState {
    pub visible: bool,
    pub show_replace: bool,
    pub focus: FindFocus,
    pub find_input: MiniInput,
    pub replace_input: MiniInput,
    pub options: SearchOptions,
    pub matches: Vec<SearchMatch>,
    pub current_match: Option<usize>,
    pub regex_error: Option<String>,
    pub find_history: Vec<String>,
    pub replace_history: Vec<String>,
    pub find_hist_pos: Option<usize>,
    pub replace_hist_pos: Option<usize>,
    pub scope_ranges: Option<Vec<(usize, usize)>>,
    /// A background search for the current query/document version is in flight.
    pub searching: bool,
    pending_gen: u64,
    cached_doc_id: u64,
    cached_doc_version: u64,
    cached_query: String,
    cached_opts: SearchOptions,
}

impl Default for FindPanelState {
    fn default() -> Self {
        Self {
            visible: false,
            show_replace: false,
            focus: FindFocus::FindInput,
            find_input: MiniInput::default(),
            replace_input: MiniInput::default(),
            options: SearchOptions::default(),
            matches: Vec::new(),
            current_match: None,
            regex_error: None,
            find_history: Vec::new(),
            replace_history: Vec::new(),
            find_hist_pos: None,
            replace_hist_pos: None,
            scope_ranges: None,
            searching: false,
            pending_gen: 0,
            cached_doc_id: 0,
            cached_doc_version: u64::MAX,
            cached_query: String::new(),
            cached_opts: SearchOptions::default(),
        }
    }
}

impl FindPanelState {
    pub fn active_input_mut(&mut self) -> &mut MiniInput {
        match self.focus {
            FindFocus::FindInput => &mut self.find_input,
            FindFocus::ReplaceInput => &mut self.replace_input,
        }
    }

    pub fn push_find_history(&mut self) {
        let q = self.find_input.text.clone();
        if q.is_empty() {
            return;
        }
        if self.find_history.last() != Some(&q) {
            self.find_history.push(q);
            if self.find_history.len() > 50 {
                self.find_history.remove(0);
            }
        }
        self.find_hist_pos = None;
    }

    pub fn push_replace_history(&mut self) {
        let r = self.replace_input.text.clone();
        if r.is_empty() {
            return;
        }
        if self.replace_history.last() != Some(&r) {
            self.replace_history.push(r);
            if self.replace_history.len() > 50 {
                self.replace_history.remove(0);
            }
        }
        self.replace_hist_pos = None;
    }

    pub fn history_up(&mut self) {
        match self.focus {
            FindFocus::FindInput => {
                if self.find_history.is_empty() {
                    return;
                }
                let next = match self.find_hist_pos {
                    None => self.find_history.len() - 1,
                    Some(i) => i.saturating_sub(1),
                };
                self.find_hist_pos = Some(next);
                self.find_input.set_text(self.find_history[next].clone());
            }
            FindFocus::ReplaceInput => {
                if self.replace_history.is_empty() {
                    return;
                }
                let next = match self.replace_hist_pos {
                    None => self.replace_history.len() - 1,
                    Some(i) => i.saturating_sub(1),
                };
                self.replace_hist_pos = Some(next);
                self.replace_input
                    .set_text(self.replace_history[next].clone());
            }
        }
    }

    pub fn history_down(&mut self) {
        match self.focus {
            FindFocus::FindInput => {
                let Some(i) = self.find_hist_pos else {
                    return;
                };
                if i + 1 < self.find_history.len() {
                    self.find_hist_pos = Some(i + 1);
                    self.find_input.set_text(self.find_history[i + 1].clone());
                } else {
                    self.find_hist_pos = None;
                    self.find_input.set_text(String::new());
                }
            }
            FindFocus::ReplaceInput => {
                let Some(i) = self.replace_hist_pos else {
                    return;
                };
                if i + 1 < self.replace_history.len() {
                    self.replace_hist_pos = Some(i + 1);
                    self.replace_input
                        .set_text(self.replace_history[i + 1].clone());
                } else {
                    self.replace_hist_pos = None;
                    self.replace_input.set_text(String::new());
                }
            }
        }
    }

    pub fn invalidate(&mut self) {
        self.cached_doc_version = u64::MAX;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteMode {
    Commands,
    ReopenEncoding,
    SaveEncoding,
    LineEnding,
    Syntax,
    Theme,
    RecentFiles,
    GoToLine,
}

#[derive(Debug, Clone)]
pub enum PaletteAction {
    RunCommand(Command),
    ReopenEncoding(EncodingId),
    SaveEncoding(EncodingId),
    SetLineEnding(LineEnding),
    SetSyntax(String),
    SetTheme(String),
    OpenRecent(PathBuf),
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub label: String,
    pub detail: Option<String>,
    pub shortcut: Option<String>,
    pub action: PaletteAction,
    pub match_indices: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct PaletteState {
    pub visible: bool,
    pub mode: PaletteMode,
    pub placeholder: String,
    pub input: MiniInput,
    pub items: Vec<PaletteItem>,
    pub selected: usize,
    pub scroll: usize,
}

impl Default for PaletteState {
    fn default() -> Self {
        Self {
            visible: false,
            mode: PaletteMode::Commands,
            placeholder: String::new(),
            input: MiniInput::default(),
            items: Vec::new(),
            selected: 0,
            scroll: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmChoice {
    Save,
    DontSave,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseContinuation {
    SingleTab,
    CloseDocIds(Vec<u64>),
    CloseAll,
    QuitEditor,
}

#[derive(Debug, Clone)]
pub struct ConfirmCloseState {
    pub tab_idx: usize,
    pub doc_title: String,
    /// Focused button index: 0 = Save, 1 = Don't Save, 2 = Cancel
    pub selected_btn: usize,
    pub continuation: CloseContinuation,
}

/// Actions the GUI shell must fulfill (OS file dialogs, clipboard, file manager, quit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiRequest {
    None,
    OpenFileDialog,
    SaveAsDialog,
    CopyToClipboard(String),
    PasteFromClipboard,
    OpenFolderInFileManager(PathBuf),
    Quit,
}

/// Single-instance IPC payload sent over Unix domain socket when opening files or piping stdin.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IpcOpenRequest {
    pub files: Vec<(PathBuf, Option<usize>, Option<usize>)>,
    pub stdin_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub wait: bool,
}

impl IpcOpenRequest {
    pub fn to_json_line(&self) -> Result<String, String> {
        let mut s = serde_json::to_string(self).map_err(|e| e.to_string())?;
        s.push('\n');
        Ok(s)
    }

    pub fn from_json_line(line: &str) -> Result<Self, String> {
        serde_json::from_str(line.trim()).map_err(|e| e.to_string())
    }
}

pub struct EditorState {
    pub settings: Settings,
    pub keymap: Keymap,
    pub theme: UiTheme,
    pub syntax_mgr: SyntaxManager,
    pub documents: Vec<Document>,
    pub active_tab: usize,
    pub mru_order: Vec<u64>,
    pub closed_tabs: Vec<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    pub find: FindPanelState,
    pub palette: PaletteState,
    pub confirm_close: Option<ConfirmCloseState>,
    pending_close_after_save_as: Option<CloseContinuation>,
    pub status_message: Option<String>,
    pub pending_chord: Option<KeyStroke>,
    pub overwrite_mode: bool,
    pub zoom_delta: f32,
    next_doc_id: u64,
    pub async_sink: Option<AsyncSink>,
    search_worker: BackgroundSearchWorker,
    smart: SmartState,
    next_request_id: u64,
    next_save_id: u64,
    /// `false` for secondary (`-n`) windows, which never write the session and so must prompt
    /// before discarding unsaved work.
    pub persists_session: bool,
    session_writer: session::SessionWriter,
}

#[derive(Default)]
struct SmartState {
    requested_key: Option<(u64, u64, usize, usize)>,
    ready_key: Option<(u64, u64, usize, usize)>,
    matches: Vec<SearchMatch>,
}

impl EditorState {
    pub fn new(cli_files: &[(PathBuf, Option<usize>, Option<usize>)]) -> Self {
        Self::new_with_options(cli_files, true)
    }

    pub fn new_with_options(
        cli_files: &[(PathBuf, Option<usize>, Option<usize>)],
        restore_session: bool,
    ) -> Self {
        let (settings, settings_err) = ensure_and_load_settings();
        let (keymap, keymap_err) = Keymap::load_with_user_overrides();
        let theme = UiTheme::by_name(&settings.theme);
        let syntax_mgr = SyntaxManager::new();
        let mut next_doc_id = 1u64;

        let (mut documents, mut active_tab, recent_files) = if restore_session {
            session::load_session(
                &mut next_doc_id,
                &settings,
                &syntax_mgr,
                &theme.syntax_theme_name,
            )
        } else {
            (Vec::new(), 0, Vec::new())
        };

        let mut status_message = settings_err.or(keymap_err);

        // Open CLI files (with optional :line:col)
        for (raw_path, line, col) in cli_files {
            let path = raw_path.canonicalize().unwrap_or_else(|_| raw_path.clone());
            if let Some(existing_idx) = documents.iter().position(|d| {
                d.file_path
                    .as_ref()
                    .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()) == path)
                    .unwrap_or(false)
            }) {
                active_tab = existing_idx;
                if let Some(l) = line {
                    documents[existing_idx].go_to_line_col(*l, *col);
                }
            } else {
                let id = next_doc_id;
                next_doc_id += 1;
                match Document::open_from_path(
                    id,
                    path.clone(),
                    &settings,
                    &syntax_mgr,
                    &theme.syntax_theme_name,
                ) {
                    Ok(mut doc) => {
                        if let Some(l) = line {
                            doc.go_to_line_col(*l, *col);
                        }
                        documents.push(doc);
                        active_tab = documents.len() - 1;
                    }
                    Err(_) if !path.exists() => {
                        // Create new file targeting `path` (like `subl newfile.txt`)
                        let mut doc =
                            Document::new_untitled(id, &settings, &theme.syntax_theme_name);
                        doc.file_path = Some(path.clone());
                        if settings.syntax_highlighting {
                            let detected = syntax_mgr.detect_syntax(Some(&path), "");
                            doc.set_syntax(detected, &theme.syntax_theme_name);
                        }
                        documents.push(doc);
                        active_tab = documents.len() - 1;
                    }
                    Err(e) => {
                        status_message = Some(format!("Failed to open {}: {e}", path.display()));
                    }
                }
            }
        }

        if documents.is_empty() {
            let id = next_doc_id;
            next_doc_id += 1;
            documents.push(Document::new_untitled(
                id,
                &settings,
                &theme.syntax_theme_name,
            ));
            active_tab = 0;
        }

        let mru_order = documents.iter().map(|d| d.id).collect();

        Self {
            settings,
            keymap,
            theme,
            syntax_mgr,
            documents,
            active_tab,
            mru_order,
            closed_tabs: Vec::new(),
            recent_files,
            find: FindPanelState::default(),
            palette: PaletteState::default(),
            confirm_close: None,
            pending_close_after_save_as: None,
            status_message,
            pending_chord: None,
            overwrite_mode: false,
            zoom_delta: 0.0,
            next_doc_id,
            async_sink: None,
            search_worker: BackgroundSearchWorker::new(),
            smart: SmartState::default(),
            next_request_id: 1,
            next_save_id: 1,
            persists_session: true,
            session_writer: session::SessionWriter::default(),
        }
    }

    /// Enable non-blocking background file loading, saving, and search. Without a sink (headless
    /// tests, tools) every operation runs synchronously as before.
    pub fn set_async_sink(&mut self, sink: AsyncSink) {
        self.async_sink = Some(sink);
    }

    pub fn effective_font_size(&self) -> f32 {
        (self.settings.font_size + self.zoom_delta).clamp(7.0, 72.0)
    }

    pub fn active_doc(&self) -> &Document {
        &self.documents[self.active_tab]
    }

    pub fn active_doc_mut(&mut self) -> &mut Document {
        &mut self.documents[self.active_tab]
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
    }

    /// Write open tabs and unsaved buffers to disk. No-op for secondary windows.
    pub fn save_session(&mut self) -> Result<(), String> {
        if !self.persists_session {
            return Ok(());
        }
        self.session_writer
            .save(
                &config_dir(),
                &self.documents,
                self.active_tab,
                &self.recent_files,
                self.settings.hot_exit,
            )
            .map_err(|e| format!("Could not back up unsaved changes: {e}"))
    }

    /// Periodic crash protection: save the session if tabs or their contents changed.
    pub fn autosave_session(&mut self) {
        if !self.persists_session || !self.settings.hot_exit {
            return;
        }
        if !self
            .session_writer
            .has_changes(&self.documents, self.active_tab)
        {
            return;
        }
        if let Err(e) = self.save_session() {
            self.set_status(e);
        }
    }

    /// `true` when exiting now cannot lose unsaved text: it is either backed up or there is none.
    pub fn can_exit_without_prompt(&self) -> bool {
        (self.persists_session && self.settings.hot_exit && !self.session_writer.last_save_failed())
            || !self.documents.iter().any(Self::doc_needs_save_prompt)
    }

    fn touch_mru(&mut self, doc_id: u64) {
        self.mru_order.retain(|&id| id != doc_id);
        self.mru_order.insert(0, doc_id);
    }

    fn record_recent(&mut self, path: PathBuf) {
        self.recent_files.retain(|p| p != &path);
        self.recent_files.insert(0, path);
        self.recent_files.truncate(self.settings.recent_files_limit);
    }

    pub fn select_tab(&mut self, idx: usize) {
        if idx < self.documents.len() {
            self.active_tab = idx;
            let id = self.documents[idx].id;
            self.touch_mru(id);
            self.find.invalidate();
        }
    }

    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.documents.len() || to >= self.documents.len() || from == to {
            return;
        }
        // Keep pinned tabs grouped on the left and unpinned tabs on the right
        if self.documents[from].pinned != self.documents[to].pinned {
            return;
        }
        let doc = self.documents.remove(from);
        self.documents.insert(to, doc);
        if self.active_tab == from {
            self.active_tab = to;
        } else if from < self.active_tab && to >= self.active_tab {
            self.active_tab -= 1;
        } else if from > self.active_tab && to <= self.active_tab {
            self.active_tab += 1;
        }
    }

    pub fn toggle_pin_tab(&mut self, idx: usize) {
        if idx >= self.documents.len() {
            return;
        }
        let active_id = self.active_doc().id;
        let now_pinned = !self.documents[idx].pinned;
        self.documents[idx].pinned = now_pinned;

        let doc = self.documents.remove(idx);
        let pinned_count = self.documents.iter().take_while(|d| d.pinned).count();
        self.documents.insert(pinned_count, doc);

        if let Some(new_active) = self.documents.iter().position(|d| d.id == active_id) {
            self.active_tab = new_active;
        }
        self.set_status(if now_pinned {
            "Tab pinned"
        } else {
            "Tab unpinned"
        });
    }

    pub fn new_tab(&mut self) {
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let doc = Document::new_untitled(id, &self.settings, &self.theme.syntax_theme_name);
        self.documents.push(doc);
        let idx = self.documents.len() - 1;
        self.select_tab(idx);
    }

    pub fn open_file(&mut self, path: PathBuf) {
        let canonical = path.canonicalize().unwrap_or(path);
        if let Some(idx) = self
            .documents
            .iter()
            .position(|d| d.file_path.as_ref() == Some(&canonical))
        {
            self.select_tab(idx);
            self.set_status(format!("Switched to {}", self.active_doc().display_title()));
            return;
        }

        if self.should_load_async(&canonical) {
            self.open_file_async(canonical);
            return;
        }

        let id = self.next_doc_id;
        self.next_doc_id += 1;
        match Document::open_from_path(
            id,
            canonical.clone(),
            &self.settings,
            &self.syntax_mgr,
            &self.theme.syntax_theme_name,
        ) {
            Ok(doc) => {
                // Replace single empty clean untitled tab if present
                let replace_empty = self.documents.len() == 1
                    && self.documents[0].file_path.is_none()
                    && self.documents[0].title_override.is_none()
                    && self.documents[0].buffer.is_empty()
                    && !self.documents[0].is_dirty();
                let info = format!(
                    "Opened {} ({}, {}{})",
                    doc.display_title(),
                    doc.encoding.short_name(),
                    doc.line_ending.display_name(),
                    if doc.is_large_file {
                        ", Large File Mode"
                    } else {
                        ""
                    }
                );
                if replace_empty {
                    self.documents[0] = doc;
                    self.select_tab(0);
                } else {
                    self.documents.push(doc);
                    let idx = self.documents.len() - 1;
                    self.select_tab(idx);
                }
                self.record_recent(canonical);
                self.set_status(info);
            }
            Err(e) => {
                self.set_status(format!("Open failed: {e}"));
            }
        }
    }

    /// Open a CLI/IPC file path (creating an unsaved buffer targeting `path` if it doesn't exist yet)
    /// and jump to optional `line` / `col`.
    pub fn open_cli_target(&mut self, path: PathBuf, line: Option<usize>, col: Option<usize>) {
        if path.exists() {
            self.open_file(path);
            if let Some(l) = line {
                self.active_doc_mut().go_to_line_col(l, col);
            }
            return;
        }

        if let Some(idx) = self
            .documents
            .iter()
            .position(|d| d.file_path.as_ref() == Some(&path))
        {
            self.select_tab(idx);
            if let Some(l) = line {
                self.active_doc_mut().go_to_line_col(l, col);
            }
            return;
        }

        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let mut doc = Document::new_untitled(id, &self.settings, &self.theme.syntax_theme_name);
        doc.file_path = Some(path.clone());
        if self.settings.syntax_highlighting {
            let detected = self.syntax_mgr.detect_syntax(Some(&path), "");
            doc.set_syntax(detected, &self.theme.syntax_theme_name);
        }

        let replace_empty = self.documents.len() == 1
            && self.documents[0].file_path.is_none()
            && self.documents[0].title_override.is_none()
            && self.documents[0].buffer.is_empty()
            && !self.documents[0].is_dirty();
        if replace_empty {
            self.documents[0] = doc;
            self.select_tab(0);
        } else {
            self.documents.push(doc);
            let idx = self.documents.len() - 1;
            self.select_tab(idx);
        }
    }

    /// Open raw bytes piped from `stdin` (`cmd | subnotepad -`) into an untitled scratch tab.
    pub fn open_stdin_bytes(&mut self, raw_bytes: &[u8]) {
        let enc = detect_encoding(raw_bytes, self.settings.fallback_encoding_id());
        let (decoded, _) = decode_bytes(raw_bytes, enc);
        let (normalized, eol) =
            LineEnding::detect_and_normalize(&decoded, self.settings.default_line_ending_id());

        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let mut doc = Document::new_untitled(id, &self.settings, &self.theme.syntax_theme_name);
        doc.buffer = TextBuffer::from_str(&normalized);
        doc.wrap_index.get_mut().invalidate_from(0);
        doc.encoding = enc;
        doc.line_ending = eol;
        doc.disk_size_bytes = raw_bytes.len() as u64;
        if self.settings.syntax_highlighting && !doc.is_large_file {
            let head = doc
                .buffer
                .slice_to_string(0, doc.buffer.len_chars().min(2048));
            let detected = self.syntax_mgr.detect_syntax(None, &head);
            doc.set_syntax(detected, &self.theme.syntax_theme_name);
        }
        if !doc.buffer.is_empty() {
            doc.history.mark_dirty_always();
        }

        let replace_empty = self.documents.len() == 1
            && self.documents[0].file_path.is_none()
            && self.documents[0].title_override.is_none()
            && self.documents[0].buffer.is_empty()
            && !self.documents[0].is_dirty();
        let line_count = doc.buffer.len_lines();
        if replace_empty {
            self.documents[0] = doc;
            self.select_tab(0);
        } else {
            self.documents.push(doc);
            let idx = self.documents.len() - 1;
            self.select_tab(idx);
        }
        self.set_status(format!("Read {line_count} line(s) from stdin"));
    }

    /// Apply an incoming single-instance IPC request (optionally attaching a `-w` wait token).
    pub fn apply_ipc_request(&mut self, req: IpcOpenRequest) {
        self.apply_ipc_request_with_wait(req, None);
    }

    pub fn apply_ipc_request_with_wait(
        &mut self,
        req: IpcOpenRequest,
        wait_token: Option<Arc<dyn Send + Sync>>,
    ) {
        let mut opened_any = false;
        for (path, line, col) in req.files {
            self.open_cli_target(path, line, col);
            if let Some(ref tok) = wait_token {
                self.active_doc_mut().wait_tokens.push(tok.clone());
            }
            opened_any = true;
        }
        if let Some(ref bytes) = req.stdin_bytes {
            self.open_stdin_bytes(bytes);
            if let Some(ref tok) = wait_token {
                self.active_doc_mut().wait_tokens.push(tok.clone());
            }
            opened_any = true;
        }
        if !opened_any {
            if let Some(tok) = wait_token {
                self.active_doc_mut().wait_tokens.push(tok);
            }
        }
    }

    pub fn attach_wait_token_to_active(&mut self, tok: Arc<dyn Send + Sync>) {
        self.active_doc_mut().wait_tokens.push(tok);
    }

    pub fn has_any_waited_tabs(&self) -> bool {
        self.documents.iter().any(|d| !d.wait_tokens.is_empty())
    }

    fn doc_needs_save_prompt(doc: &Document) -> bool {
        !doc.read_only && doc.is_dirty() && !(doc.file_path.is_none() && doc.buffer.is_empty())
    }

    /// Force-close a tab immediately without prompting (discards unsaved changes).
    pub fn force_close_tab(&mut self, idx: usize) {
        if idx >= self.documents.len() {
            return;
        }
        let doc = self.documents.remove(idx);
        if let Some(ref l) = doc.loading {
            l.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.mru_order.retain(|&id| id != doc.id);
        if let Some(p) = doc.file_path {
            self.closed_tabs.push(p);
            if self.closed_tabs.len() > 30 {
                self.closed_tabs.remove(0);
            }
        }
        if self.documents.is_empty() {
            self.new_tab();
        } else if self.active_tab >= self.documents.len() {
            self.active_tab = self.documents.len() - 1;
        }
        self.find.invalidate();
    }

    /// Request closing tab `idx`; protects pinned tabs and prompts if unsaved changes exist.
    pub fn close_tab(&mut self, idx: usize) {
        if idx >= self.documents.len() {
            return;
        }
        if self.documents[idx].pinned {
            self.set_status("Tab is pinned (right-click tab to Unpin)");
            return;
        }
        self.close_tab_ignoring_pin(idx);
    }

    /// Explicit "Close" from tab context menu (unpins if pinned, still prompts if dirty).
    pub fn close_tab_ignoring_pin(&mut self, idx: usize) {
        if idx >= self.documents.len() {
            return;
        }
        self.documents[idx].pinned = false;
        if Self::doc_needs_save_prompt(&self.documents[idx]) {
            self.select_tab(idx);
            self.palette.visible = false;
            self.confirm_close = Some(ConfirmCloseState {
                tab_idx: idx,
                doc_title: self.documents[idx].display_title(),
                selected_btn: 0,
                continuation: CloseContinuation::SingleTab,
            });
        } else {
            self.force_close_tab(idx);
        }
    }

    fn close_doc_ids_batch(&mut self, mut doc_ids: Vec<u64>) {
        // First pass: immediately close all clean target tabs
        let mut remaining_dirty = Vec::new();
        for id in doc_ids.drain(..) {
            if let Some(idx) = self.documents.iter().position(|d| d.id == id) {
                if self.documents[idx].pinned {
                    continue;
                }
                if Self::doc_needs_save_prompt(&self.documents[idx]) {
                    remaining_dirty.push(id);
                } else {
                    self.force_close_tab(idx);
                }
            }
        }

        // Second pass: prompt sequentially for dirty tabs
        while let Some(first_id) = remaining_dirty.first().copied() {
            remaining_dirty.remove(0);
            if let Some(idx) = self.documents.iter().position(|d| d.id == first_id) {
                self.select_tab(idx);
                self.palette.visible = false;
                self.confirm_close = Some(ConfirmCloseState {
                    tab_idx: idx,
                    doc_title: self.documents[idx].display_title(),
                    selected_btn: 0,
                    continuation: CloseContinuation::CloseDocIds(remaining_dirty),
                });
                break;
            }
        }
    }

    pub fn close_other_tabs(&mut self, keep_idx: usize) {
        if keep_idx >= self.documents.len() {
            return;
        }
        let keep_id = self.documents[keep_idx].id;
        let ids: Vec<u64> = self
            .documents
            .iter()
            .filter(|d| d.id != keep_id && !d.pinned)
            .map(|d| d.id)
            .collect();
        self.close_doc_ids_batch(ids);
        if let Some(new_idx) = self.documents.iter().position(|d| d.id == keep_id) {
            self.select_tab(new_idx);
        }
    }

    pub fn close_tabs_to_right(&mut self, from_idx: usize) {
        if from_idx >= self.documents.len() {
            return;
        }
        let ids: Vec<u64> = self
            .documents
            .iter()
            .skip(from_idx + 1)
            .filter(|d| !d.pinned)
            .map(|d| d.id)
            .collect();
        self.close_doc_ids_batch(ids);
    }

    pub fn copy_tab_file_path(&mut self, idx: usize) -> UiRequest {
        let Some(doc) = self.documents.get(idx) else {
            return UiRequest::None;
        };
        if let Some(ref p) = doc.file_path {
            let s = p.to_string_lossy().into_owned();
            self.set_status(format!("Copied path: {s}"));
            UiRequest::CopyToClipboard(s)
        } else {
            self.set_status("Tab has no file path on disk");
            UiRequest::None
        }
    }

    pub fn copy_tab_file_name(&mut self, idx: usize) -> UiRequest {
        let Some(doc) = self.documents.get(idx) else {
            return UiRequest::None;
        };
        let name = doc.display_title();
        self.set_status(format!("Copied filename: {name}"));
        UiRequest::CopyToClipboard(name)
    }

    pub fn open_tab_containing_folder(&mut self, idx: usize) -> UiRequest {
        let Some(doc) = self.documents.get(idx) else {
            return UiRequest::None;
        };
        if let Some(dir) = doc.file_path.as_ref().and_then(|p| p.parent()) {
            let d = dir.to_path_buf();
            self.set_status(format!("Opening folder: {}", d.display()));
            UiRequest::OpenFolderInFileManager(d)
        } else {
            self.set_status("Tab has no folder on disk");
            UiRequest::None
        }
    }

    pub fn request_close_all_tabs(&mut self) {
        // Close all clean unpinned tabs first from right to left
        let mut i = self.documents.len();
        while i > 0 {
            i -= 1;
            if self.documents[i].pinned {
                continue;
            }
            if !Self::doc_needs_save_prompt(&self.documents[i]) {
                if self.documents.len() == 1
                    && self.documents[0].file_path.is_none()
                    && self.documents[0].buffer.is_empty()
                    && !self.documents[0].is_dirty()
                {
                    break;
                }
                self.force_close_tab(i);
            }
        }

        // If any remaining unpinned tab has unsaved changes, prompt for it
        if let Some(dirty_idx) = self
            .documents
            .iter()
            .position(|d| !d.pinned && Self::doc_needs_save_prompt(d))
        {
            self.select_tab(dirty_idx);
            self.palette.visible = false;
            self.confirm_close = Some(ConfirmCloseState {
                tab_idx: dirty_idx,
                doc_title: self.documents[dirty_idx].display_title(),
                selected_btn: 0,
                continuation: CloseContinuation::CloseAll,
            });
        }
    }

    pub fn request_quit(&mut self) -> UiRequest {
        if self.documents.iter().any(|d| d.saving.is_some()) {
            self.set_status("Waiting for save to finish before quitting...");
            return UiRequest::None;
        }
        if !self.can_exit_without_prompt() {
            if let Some(dirty_idx) = self.documents.iter().position(Self::doc_needs_save_prompt) {
                self.select_tab(dirty_idx);
                self.palette.visible = false;
                self.confirm_close = Some(ConfirmCloseState {
                    tab_idx: dirty_idx,
                    doc_title: self.documents[dirty_idx].display_title(),
                    selected_btn: 0,
                    continuation: CloseContinuation::QuitEditor,
                });
                return UiRequest::None;
            }
        }
        UiRequest::Quit
    }

    fn continue_after_confirmed_close(&mut self, continuation: CloseContinuation) -> UiRequest {
        match continuation {
            CloseContinuation::SingleTab => UiRequest::None,
            CloseContinuation::CloseDocIds(ids) => {
                self.close_doc_ids_batch(ids);
                UiRequest::None
            }
            CloseContinuation::CloseAll => {
                self.request_close_all_tabs();
                UiRequest::None
            }
            CloseContinuation::QuitEditor => self.request_quit(),
        }
    }

    pub fn resolve_confirm_close(&mut self, choice: ConfirmChoice) -> UiRequest {
        let Some(dialog) = self.confirm_close.take() else {
            return UiRequest::None;
        };
        let idx = dialog.tab_idx;
        if idx >= self.documents.len() {
            return UiRequest::None;
        }

        match choice {
            ConfirmChoice::Cancel => UiRequest::None,
            ConfirmChoice::DontSave => {
                self.force_close_tab(idx);
                self.continue_after_confirmed_close(dialog.continuation)
            }
            ConfirmChoice::Save => {
                self.select_tab(idx);
                let trim = self.settings.trim_trailing_white_space_on_save;
                match self.documents[idx].save(trim) {
                    Ok(msg) => {
                        self.set_status(msg);
                        self.force_close_tab(idx);
                        self.continue_after_confirmed_close(dialog.continuation)
                    }
                    Err(e) if e == "NEEDS_SAVE_AS" => {
                        self.pending_close_after_save_as = Some(dialog.continuation);
                        UiRequest::SaveAsDialog
                    }
                    Err(e) => {
                        self.set_status(e);
                        UiRequest::None
                    }
                }
            }
        }
    }

    pub fn cancel_pending_save_as(&mut self) {
        self.pending_close_after_save_as = None;
    }

    pub fn reopen_closed_tab(&mut self) {
        if let Some(p) = self.closed_tabs.pop() {
            self.open_file(p);
        } else {
            self.set_status("No recently closed tabs");
        }
    }

    pub fn reload_config(&mut self) {
        let prev_syntax_enabled = self.settings.syntax_highlighting;
        let (new_settings, s_err) = ensure_and_load_settings();
        let (new_keymap, k_err) = Keymap::load_with_user_overrides();
        let new_theme = UiTheme::by_name(&new_settings.theme);

        self.settings = new_settings;
        self.keymap = new_keymap;
        self.theme = new_theme;
        let theme_syn = self.theme.syntax_theme_name.clone();
        let now_syntax_enabled = self.settings.syntax_highlighting;

        for doc in &mut self.documents {
            if prev_syntax_enabled && !now_syntax_enabled {
                doc.set_syntax("Plain Text".into(), &theme_syn);
            } else if now_syntax_enabled && !doc.is_large_file && doc.syntax_name == "Plain Text" {
                let detected =
                    if doc.title_override.as_deref() == Some("Default Settings (Read-Only)") {
                        "JSON".to_string()
                    } else {
                        let head = doc
                            .buffer
                            .slice_to_string(0, doc.buffer.len_chars().min(2048));
                        self.syntax_mgr
                            .detect_syntax(doc.file_path.as_deref(), &head)
                    };
                doc.set_syntax(detected, &theme_syn);
            } else {
                doc.update_theme(&theme_syn);
            }
        }

        if let Some(err) = s_err.or(k_err) {
            self.set_status(err);
        } else {
            self.set_status("Reloaded settings.json & keymap.json");
        }
    }

    pub fn check_external_modifications(&mut self) -> bool {
        let mut any_changed = false;
        let settings = self.settings.clone();
        for idx in 0..self.documents.len() {
            if self.documents[idx].loading.is_some() || self.documents[idx].saving.is_some() {
                continue;
            }
            if self.documents[idx].check_external_change() {
                any_changed = true;
                if !self.documents[idx].is_dirty() {
                    let _ = self.reload_doc_idx(idx, &settings);
                    if idx == self.active_tab {
                        self.set_status("File changed on disk — reloaded automatically");
                    }
                } else if idx == self.active_tab {
                    self.set_status(
                        "File changed on disk (F5 to reload, or save twice to overwrite)",
                    );
                }
            }
        }
        if any_changed {
            self.find.invalidate();
        }
        any_changed
    }

    // --- Find & Replace ---

    /// Async-aware refresh used by the renderer and typing handlers: with a background sink the
    /// scan runs off-thread and results arrive via `AsyncEvent::SearchCompleted`; otherwise it is
    /// identical to `refresh_find_matches_blocking`.
    pub fn refresh_find_matches(&mut self) {
        let Some(sink) = self.async_sink.clone() else {
            self.refresh_find_matches_blocking();
            return;
        };
        if !self.find.visible {
            if self.find.find_input.text.is_empty() {
                self.find.matches.clear();
                self.find.current_match = None;
                self.find.searching = false;
            }
            return;
        }
        let doc = &self.documents[self.active_tab];
        let doc_id = doc.id;
        let doc_version = doc.version;
        let needs_recompute = self.find.cached_doc_id != doc_id
            || self.find.cached_doc_version != doc_version
            || self.find.cached_query != self.find.find_input.text
            || self.find.cached_opts != self.find.options;
        if !needs_recompute {
            return;
        }
        let doc_changed =
            self.find.cached_doc_id != doc_id || self.find.cached_doc_version != doc_version;

        self.find.cached_doc_id = doc_id;
        self.find.cached_doc_version = doc_version;
        self.find.cached_query = self.find.find_input.text.clone();
        self.find.cached_opts = self.find.options.clone();

        if doc_changed {
            // Old match offsets no longer line up with the buffer
            self.find.matches.clear();
            self.find.current_match = None;
        }
        if self.find.find_input.text.is_empty() {
            self.search_worker.cancel_find();
            self.find.searching = false;
            self.find.regex_error = None;
            self.find.matches.clear();
            self.find.current_match = None;
            return;
        }

        let rope = self.documents[self.active_tab].buffer.rope().clone();
        let scopes = if self.find.options.in_selection {
            self.find.scope_ranges.clone()
        } else {
            None
        };
        let job = FindSearchJob {
            generation: 0,
            doc_id,
            doc_version,
            rope,
            query: self.find.find_input.text.clone(),
            options: self.find.options.clone(),
            scopes,
            sink,
        };
        self.find.pending_gen = self.search_worker.submit_find(job);
        self.find.searching = true;
    }

    fn set_find_results(&mut self, matches: Vec<SearchMatch>) {
        let doc = &self.documents[self.active_tab];
        let caret = doc.selections.primary().start();
        self.find.current_match = matches
            .iter()
            .position(|m| m.start == caret && m.end == doc.selections.primary().end())
            .or_else(|| search::find_next_index(&matches, caret, self.find.options.wrap_around));
        self.find.matches = matches;
    }

    /// Synchronous refresh (used by Find Next/Prev, Replace, Find All which need results now).
    pub fn refresh_find_matches_blocking(&mut self) {
        if !self.find.visible && self.find.find_input.text.is_empty() {
            self.find.matches.clear();
            self.find.current_match = None;
            return;
        }
        let doc = &self.documents[self.active_tab];
        let needs_recompute = self.find.searching
            || self.find.cached_doc_id != doc.id
            || self.find.cached_doc_version != doc.version
            || self.find.cached_query != self.find.find_input.text
            || self.find.cached_opts != self.find.options;

        if !needs_recompute {
            return;
        }

        // Invalidate any in-flight background search for this state
        self.search_worker.cancel_find();
        self.find.searching = false;

        self.find.cached_doc_id = doc.id;
        self.find.cached_doc_version = doc.version;
        self.find.cached_query = self.find.find_input.text.clone();
        self.find.cached_opts = self.find.options.clone();

        let scopes = if self.find.options.in_selection {
            self.find.scope_ranges.as_deref()
        } else {
            None
        };

        match search::find_all(
            &doc.buffer,
            &self.find.find_input.text,
            &self.find.options,
            scopes,
        ) {
            Ok(matches) => {
                self.find.regex_error = None;
                let caret = doc.selections.primary().start();
                self.find.current_match = matches
                    .iter()
                    .position(|m| m.start == caret && m.end == doc.selections.primary().end())
                    .or_else(|| {
                        search::find_next_index(&matches, caret, self.find.options.wrap_around)
                    });
                self.find.matches = matches;
            }
            Err(e) => {
                self.find.regex_error = Some(e);
                self.find.matches.clear();
                self.find.current_match = None;
            }
        }
    }

    pub fn open_find_panel(&mut self, show_replace: bool) {
        self.palette.visible = false;
        self.find.visible = true;
        self.find.show_replace = show_replace;
        self.find.focus = FindFocus::FindInput;

        let doc = &self.documents[self.active_tab];
        let primary = doc.selections.primary();
        if !primary.is_empty() {
            let sel_text = doc.buffer.slice_to_string(primary.start(), primary.end());
            if sel_text.contains('\n') {
                // Multi-line selection: enable "In Selection" scope automatically (Sublime/N++ style)
                self.find.options.in_selection = true;
                self.find.scope_ranges = Some(
                    doc.selections
                        .selections()
                        .iter()
                        .filter(|s| !s.is_empty())
                        .map(|s| (s.start(), s.end()))
                        .collect(),
                );
            } else if sel_text.chars().count() <= 256 {
                self.find.options.in_selection = false;
                self.find.scope_ranges = None;
                self.find.find_input.set_text(sel_text);
            }
        } else {
            self.find.options.in_selection = false;
            self.find.scope_ranges = None;
            if let Some((ws, we)) = doc.buffer.word_range_at(primary.head) {
                let word = doc.buffer.slice_to_string(ws, we);
                if !word.is_empty() && self.find.find_input.text.is_empty() {
                    self.find.find_input.set_text(word);
                }
            }
        }
        self.find.find_input.select_all();
        self.find.invalidate();
        self.refresh_find_matches();
    }

    pub fn toggle_in_selection(&mut self) {
        self.find.options.in_selection = !self.find.options.in_selection;
        if self.find.options.in_selection {
            let doc = &self.documents[self.active_tab];
            let ranges: Vec<(usize, usize)> = doc
                .selections
                .selections()
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| (s.start(), s.end()))
                .collect();
            self.find.scope_ranges = if ranges.is_empty() {
                None
            } else {
                Some(ranges)
            };
        } else {
            self.find.scope_ranges = None;
        }
        self.find.invalidate();
        self.refresh_find_matches();
    }

    pub fn find_next(&mut self) {
        self.find.push_find_history();
        self.refresh_find_matches_blocking();
        if self.find.matches.is_empty() {
            self.set_status("No matches found");
            return;
        }
        let from = self.active_doc().selections.primary().end();
        if let Some(idx) =
            search::find_next_index(&self.find.matches, from, self.find.options.wrap_around)
        {
            let m = self.find.matches[idx];
            self.find.current_match = Some(idx);
            self.active_doc_mut()
                .selections
                .set_primary(Selection::range(m.start, m.end));
        } else {
            self.set_status("Reached end of document");
        }
    }

    pub fn find_prev(&mut self) {
        self.find.push_find_history();
        self.refresh_find_matches_blocking();
        if self.find.matches.is_empty() {
            self.set_status("No matches found");
            return;
        }
        let from = self.active_doc().selections.primary().start();
        if let Some(idx) =
            search::find_prev_index(&self.find.matches, from, self.find.options.wrap_around)
        {
            let m = self.find.matches[idx];
            self.find.current_match = Some(idx);
            self.active_doc_mut()
                .selections
                .set_primary(Selection::range(m.start, m.end));
        } else {
            self.set_status("Reached start of document");
        }
    }

    pub fn find_all_to_cursors(&mut self) {
        self.find.push_find_history();
        self.refresh_find_matches_blocking();
        let matches = self.find.matches.clone();
        let count = self.active_doc_mut().select_matches(&matches);
        if count > 0 {
            self.find.visible = false;
            self.set_status(format!("Selected {count} matches as cursors"));
        } else {
            self.set_status("No matches found");
        }
    }

    pub fn replace_one(&mut self) {
        self.find.push_find_history();
        self.find.push_replace_history();
        self.refresh_find_matches_blocking();
        if self.find.matches.is_empty() {
            self.set_status("No matches to replace");
            return;
        }

        let primary = self.active_doc().selections.primary();
        let on_match = self
            .find
            .matches
            .iter()
            .position(|m| m.start == primary.start() && m.end == primary.end());

        if let Some(idx) = on_match {
            let m = self.find.matches[idx];
            let matched = self.active_doc().buffer.slice_to_string(m.start, m.end);
            match search::compute_replacement(
                &matched,
                &self.find.find_input.text,
                &self.find.replace_input.text,
                &self.find.options,
            ) {
                Ok(rep) => {
                    self.active_doc_mut().apply_edits_atomic(
                        vec![(m.start, m.end, rep)],
                        None,
                        None,
                    );
                    self.find.invalidate();
                    self.find_next();
                }
                Err(e) => self.set_status(format!("Replace error: {e}")),
            }
        } else {
            self.find_next();
        }
    }

    pub fn replace_all(&mut self) {
        self.find.push_find_history();
        self.find.push_replace_history();
        self.refresh_find_matches_blocking();
        if self.find.matches.is_empty() {
            self.set_status("No matches to replace");
            return;
        }

        // The highlighted list is capped for display; replacing must cover every match
        let scopes = if self.find.options.in_selection {
            self.find.scope_ranges.as_deref()
        } else {
            None
        };
        let matches = match search::find_all_with_limit(
            &self.active_doc().buffer,
            &self.find.find_input.text,
            &self.find.options,
            scopes,
            usize::MAX,
        ) {
            Ok(m) => m,
            Err(e) => {
                self.set_status(format!("Replace error: {e}"));
                return;
            }
        };
        let replacements = match search::compute_replacements_batch(
            &self.active_doc().buffer,
            &matches,
            &self.find.find_input.text,
            &self.find.replace_input.text,
            &self.find.options,
        ) {
            Ok(r) => r,
            Err(e) => {
                self.set_status(format!("Replace error: {e}"));
                return;
            }
        };

        let edits: Vec<(usize, usize, String)> = matches
            .iter()
            .zip(replacements)
            .map(|(m, rep)| (m.start, m.end, rep))
            .collect();
        let count = self.active_doc_mut().apply_edits_atomic(edits, None, None);
        self.find.invalidate();
        self.refresh_find_matches();
        self.set_status(format!("Replaced {count} occurrences (Ctrl+Z to undo all)"));
    }

    // --- Command Palette & Pickers ---

    pub fn open_palette(&mut self, mode: PaletteMode) {
        self.palette.visible = true;
        self.palette.mode = mode;
        self.palette.input.set_text(String::new());
        self.palette.selected = 0;
        self.palette.scroll = 0;
        self.palette.placeholder = match mode {
            PaletteMode::Commands => "Type a command...".into(),
            PaletteMode::ReopenEncoding => "Reopen with Encoding...".into(),
            PaletteMode::SaveEncoding => "Save with Encoding...".into(),
            PaletteMode::LineEnding => "Convert Line Endings...".into(),
            PaletteMode::Syntax => "Set Syntax...".into(),
            PaletteMode::Theme => "Select Theme...".into(),
            PaletteMode::RecentFiles => "Open Recent File...".into(),
            PaletteMode::GoToLine => "Go to line[:col] (e.g. 42 or 42:10)...".into(),
        };
        self.rebuild_palette_items();
    }

    pub fn rebuild_palette_items(&mut self) {
        let query = self.palette.input.text.trim();
        let mut raw: Vec<(String, Option<String>, Option<String>, PaletteAction)> = Vec::new();

        match self.palette.mode {
            PaletteMode::Commands => {
                for &cmd in Command::palette_commands() {
                    raw.push((
                        cmd.label().to_string(),
                        None,
                        self.keymap.shortcut_label(cmd).map(|s| s.to_string()),
                        PaletteAction::RunCommand(cmd),
                    ));
                }
            }
            PaletteMode::ReopenEncoding => {
                let cur = self.active_doc().encoding;
                for &enc in EncodingId::ALL {
                    let detail = if enc == cur {
                        Some("Current".to_string())
                    } else {
                        None
                    };
                    raw.push((
                        enc.display_name().to_string(),
                        detail,
                        None,
                        PaletteAction::ReopenEncoding(enc),
                    ));
                }
            }
            PaletteMode::SaveEncoding => {
                let cur = self.active_doc().encoding;
                for &enc in EncodingId::ALL {
                    let detail = if enc == cur {
                        Some("Current".to_string())
                    } else {
                        None
                    };
                    raw.push((
                        enc.display_name().to_string(),
                        detail,
                        None,
                        PaletteAction::SaveEncoding(enc),
                    ));
                }
            }
            PaletteMode::LineEnding => {
                let cur = self.active_doc().line_ending;
                for eol in [LineEnding::Lf, LineEnding::Crlf, LineEnding::Cr] {
                    raw.push((
                        eol.long_name().to_string(),
                        if eol == cur {
                            Some("Current".into())
                        } else {
                            None
                        },
                        None,
                        PaletteAction::SetLineEnding(eol),
                    ));
                }
            }
            PaletteMode::Syntax => {
                let cur = self.active_doc().syntax_name.clone();
                for name in self.syntax_mgr.available_syntaxes() {
                    let detail = if name == cur {
                        Some("Current".into())
                    } else {
                        None
                    };
                    raw.push((name.clone(), detail, None, PaletteAction::SetSyntax(name)));
                }
            }
            PaletteMode::Theme => {
                let cur = self.theme.name.clone();
                for &name in UiTheme::builtin_names() {
                    raw.push((
                        name.to_string(),
                        if name == cur {
                            Some("Current".into())
                        } else {
                            None
                        },
                        None,
                        PaletteAction::SetTheme(name.to_string()),
                    ));
                }
            }
            PaletteMode::RecentFiles => {
                for p in &self.recent_files {
                    let label = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_string();
                    raw.push((
                        label,
                        Some(p.to_string_lossy().into_owned()),
                        None,
                        PaletteAction::OpenRecent(p.clone()),
                    ));
                }
            }
            PaletteMode::GoToLine => {
                self.palette.items.clear();
                self.palette.selected = 0;
                return;
            }
        }

        let mut scored: Vec<(i32, PaletteItem)> = raw
            .into_iter()
            .filter_map(|(label, detail, shortcut, action)| {
                let (score, indices) = fuzzy_match(query, &label)?;
                Some((
                    score,
                    PaletteItem {
                        label,
                        detail,
                        shortcut,
                        action,
                        match_indices: indices,
                    },
                ))
            })
            .collect();

        if !query.is_empty() {
            scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        }
        self.palette.items = scored.into_iter().map(|(_, item)| item).collect();
        self.palette.selected = 0;
        self.palette.scroll = 0;
    }

    pub fn confirm_palette(&mut self) -> UiRequest {
        if self.palette.mode == PaletteMode::GoToLine {
            let txt = self.palette.input.text.trim().trim_start_matches(':');
            let mut parts = txt.split(':');
            if let Some(line) = parts.next().and_then(|s| s.parse::<usize>().ok()) {
                let col = parts.next().and_then(|s| s.parse::<usize>().ok());
                self.active_doc_mut().go_to_line_col(line, col);
                self.set_status(format!("Moved to line {line}"));
            }
            self.palette.visible = false;
            return UiRequest::None;
        }

        let Some(item) = self.palette.items.get(self.palette.selected).cloned() else {
            self.palette.visible = false;
            return UiRequest::None;
        };
        self.palette.visible = false;

        match item.action {
            PaletteAction::RunCommand(cmd) => self.execute_command(cmd),
            PaletteAction::ReopenEncoding(enc) => {
                self.reopen_active_with_encoding(enc);
                self.find.invalidate();
                UiRequest::None
            }
            PaletteAction::SaveEncoding(enc) => {
                let trim = self.settings.trim_trailing_white_space_on_save;
                match self.active_doc_mut().save_with_encoding(enc, trim) {
                    Ok(msg) => self.set_status(msg),
                    Err(e) => self.set_status(e),
                }
                UiRequest::None
            }
            PaletteAction::SetLineEnding(eol) => {
                self.active_doc_mut().set_line_ending(eol);
                self.set_status(format!("Line ending set to {}", eol.long_name()));
                UiRequest::None
            }
            PaletteAction::SetSyntax(name) => {
                let theme_syn = self.theme.syntax_theme_name.clone();
                self.active_doc_mut().set_syntax(name.clone(), &theme_syn);
                self.set_status(format!("Syntax: {name}"));
                UiRequest::None
            }
            PaletteAction::SetTheme(name) => {
                self.theme = UiTheme::by_name(&name);
                let theme_syn = self.theme.syntax_theme_name.clone();
                for doc in &mut self.documents {
                    doc.update_theme(&theme_syn);
                }
                self.set_status(format!("Theme: {}", self.theme.name));
                UiRequest::None
            }
            PaletteAction::OpenRecent(path) => {
                self.open_file(path);
                UiRequest::None
            }
        }
    }

    pub fn execute_command(&mut self, cmd: Command) -> UiRequest {
        match cmd {
            Command::NewTab => {
                self.new_tab();
                UiRequest::None
            }
            Command::OpenFile => UiRequest::OpenFileDialog,
            Command::Save => {
                if self.async_sink.is_some() && self.active_doc().file_path.is_some() {
                    let idx = self.active_tab;
                    self.start_async_save(idx);
                    return UiRequest::None;
                }
                let trim = self.settings.trim_trailing_white_space_on_save;
                let saved_path = self.active_doc().file_path.clone();
                match self.active_doc_mut().save(trim) {
                    Ok(msg) => {
                        self.set_status(msg);
                        if saved_path.as_ref() == Some(&user_settings_path())
                            || saved_path.as_ref() == Some(&user_keymap_path())
                        {
                            self.reload_config();
                        }
                        UiRequest::None
                    }
                    Err(e) if e == "NEEDS_SAVE_AS" => UiRequest::SaveAsDialog,
                    Err(e) => {
                        self.set_status(e);
                        UiRequest::None
                    }
                }
            }
            Command::SaveAs => UiRequest::SaveAsDialog,
            Command::SaveAll => {
                let trim = self.settings.trim_trailing_white_space_on_save;
                let mut saved = 0usize;
                let mut failure = None;
                for doc in &mut self.documents {
                    if doc.is_dirty() && doc.file_path.is_some() {
                        match doc.save(trim) {
                            Ok(_) => saved += 1,
                            Err(e) => failure = Some(format!("{}: {e}", doc.display_title())),
                        }
                    }
                }
                self.set_status(match failure {
                    Some(f) => format!("Saved {saved} file(s). {f}"),
                    None => format!("Saved {saved} file(s)"),
                });
                UiRequest::None
            }
            Command::ReloadFromDisk => {
                let settings = self.settings.clone();
                let idx = self.active_tab;
                match self.reload_doc_idx(idx, &settings) {
                    Ok(msg) => self.set_status(msg),
                    Err(e) => self.set_status(e),
                }
                self.find.invalidate();
                UiRequest::None
            }
            Command::CloseTab => {
                let idx = self.active_tab;
                self.close_tab(idx);
                UiRequest::None
            }
            Command::CloseOtherTabs => {
                let idx = self.active_tab;
                self.close_other_tabs(idx);
                UiRequest::None
            }
            Command::CloseTabsToRight => {
                let idx = self.active_tab;
                self.close_tabs_to_right(idx);
                UiRequest::None
            }
            Command::CloseAllTabs => {
                self.request_close_all_tabs();
                UiRequest::None
            }
            Command::TogglePinTab => {
                let idx = self.active_tab;
                self.toggle_pin_tab(idx);
                UiRequest::None
            }
            Command::ReopenClosedTab => {
                self.reopen_closed_tab();
                UiRequest::None
            }
            Command::CopyFilePath => {
                let idx = self.active_tab;
                self.copy_tab_file_path(idx)
            }
            Command::CopyFileName => {
                let idx = self.active_tab;
                self.copy_tab_file_name(idx)
            }
            Command::OpenContainingFolder => {
                let idx = self.active_tab;
                self.open_tab_containing_folder(idx)
            }
            Command::NextTab => {
                if !self.documents.is_empty() {
                    let next = (self.active_tab + 1) % self.documents.len();
                    self.select_tab(next);
                }
                UiRequest::None
            }
            Command::PrevTab => {
                if !self.documents.is_empty() {
                    let prev = if self.active_tab == 0 {
                        self.documents.len() - 1
                    } else {
                        self.active_tab - 1
                    };
                    self.select_tab(prev);
                }
                UiRequest::None
            }
            Command::MruNextTab => {
                if self.mru_order.len() > 1 {
                    let target_id = self.mru_order[1];
                    if let Some(idx) = self.documents.iter().position(|d| d.id == target_id) {
                        self.select_tab(idx);
                    }
                }
                UiRequest::None
            }
            Command::SelectTab1 => {
                self.select_tab(0);
                UiRequest::None
            }
            Command::SelectTab2 => {
                self.select_tab(1);
                UiRequest::None
            }
            Command::SelectTab3 => {
                self.select_tab(2);
                UiRequest::None
            }
            Command::SelectTab4 => {
                self.select_tab(3);
                UiRequest::None
            }
            Command::SelectTab5 => {
                self.select_tab(4);
                UiRequest::None
            }
            Command::SelectTab6 => {
                self.select_tab(5);
                UiRequest::None
            }
            Command::SelectTab7 => {
                self.select_tab(6);
                UiRequest::None
            }
            Command::SelectTab8 => {
                self.select_tab(7);
                UiRequest::None
            }
            Command::SelectTab9 => {
                if !self.documents.is_empty() {
                    self.select_tab(8.min(self.documents.len() - 1));
                }
                UiRequest::None
            }
            Command::Undo => {
                self.active_doc_mut().undo();
                self.find.invalidate();
                UiRequest::None
            }
            Command::Redo => {
                self.active_doc_mut().redo();
                self.find.invalidate();
                UiRequest::None
            }
            Command::Copy => UiRequest::CopyToClipboard(self.active_doc().copy_text()),
            Command::Cut => {
                let text = self.active_doc_mut().cut_text();
                self.find.invalidate();
                UiRequest::CopyToClipboard(text)
            }
            Command::Paste => UiRequest::PasteFromClipboard,
            Command::SelectAll => {
                self.active_doc_mut().select_all();
                UiRequest::None
            }
            Command::DuplicateLine => {
                self.active_doc_mut().duplicate_lines();
                UiRequest::None
            }
            Command::DeleteLine => {
                self.active_doc_mut().delete_lines();
                UiRequest::None
            }
            Command::MoveLineUp => {
                self.active_doc_mut().move_lines_up();
                UiRequest::None
            }
            Command::MoveLineDown => {
                self.active_doc_mut().move_lines_down();
                UiRequest::None
            }
            Command::IndentLines => {
                self.active_doc_mut().indent_lines();
                UiRequest::None
            }
            Command::UnindentLines => {
                self.active_doc_mut().unindent_lines();
                UiRequest::None
            }
            Command::TrimTrailingWhitespace => {
                let n = self.active_doc_mut().trim_trailing_whitespace();
                self.set_status(format!("Trimmed trailing whitespace on {n} line(s)"));
                UiRequest::None
            }
            Command::ToggleOverwrite => {
                self.overwrite_mode = !self.overwrite_mode;
                let mode = if self.overwrite_mode {
                    "Overwrite (OVR)"
                } else {
                    "Insert (INS)"
                };
                self.set_status(format!("Mode: {mode}"));
                UiRequest::None
            }
            Command::QuickAddNext => {
                self.active_doc_mut().quick_add_next();
                UiRequest::None
            }
            Command::QuickSkipNext => {
                self.active_doc_mut().quick_skip_next();
                UiRequest::None
            }
            Command::SelectAllOccurrences => {
                let n = self.active_doc_mut().select_all_occurrences();
                self.set_status(format!("Selected {n} occurrence(s)"));
                UiRequest::None
            }
            Command::CollapseCursors => {
                self.active_doc_mut().selections.collapse_to_primary();
                UiRequest::None
            }
            Command::OpenFind => {
                self.open_find_panel(false);
                UiRequest::None
            }
            Command::OpenReplace => {
                self.open_find_panel(true);
                UiRequest::None
            }
            Command::FindNext => {
                self.find_next();
                UiRequest::None
            }
            Command::FindPrev => {
                self.find_prev();
                UiRequest::None
            }
            Command::FindAllToCursors => {
                self.find_all_to_cursors();
                UiRequest::None
            }
            Command::ReplaceOne => {
                self.replace_one();
                UiRequest::None
            }
            Command::ReplaceAll => {
                self.replace_all();
                UiRequest::None
            }
            Command::UseSelectionForFind => {
                let primary = self.active_doc().selections.primary();
                if !primary.is_empty() {
                    let s = self
                        .active_doc()
                        .buffer
                        .slice_to_string(primary.start(), primary.end());
                    self.find.find_input.set_text(s);
                    self.find.invalidate();
                    self.refresh_find_matches();
                    self.set_status("Copied selection to Find");
                }
                UiRequest::None
            }
            Command::OpenGoToLine => {
                self.open_palette(PaletteMode::GoToLine);
                UiRequest::None
            }
            Command::OpenReopenEncodingPalette => {
                self.open_palette(PaletteMode::ReopenEncoding);
                UiRequest::None
            }
            Command::OpenSaveEncodingPalette => {
                self.open_palette(PaletteMode::SaveEncoding);
                UiRequest::None
            }
            Command::OpenLineEndingPalette => {
                self.open_palette(PaletteMode::LineEnding);
                UiRequest::None
            }
            Command::OpenSyntaxPalette => {
                self.open_palette(PaletteMode::Syntax);
                UiRequest::None
            }
            Command::OpenThemePalette => {
                self.open_palette(PaletteMode::Theme);
                UiRequest::None
            }
            Command::OpenRecentFilesPalette => {
                self.open_palette(PaletteMode::RecentFiles);
                UiRequest::None
            }
            Command::ToggleWordWrap => {
                let doc = self.active_doc_mut();
                doc.word_wrap = !doc.word_wrap;
                let state = if doc.word_wrap { "ON" } else { "OFF" };
                self.set_status(format!("Word Wrap: {state}"));
                UiRequest::None
            }
            Command::ToggleLineNumbers => {
                self.settings.show_line_numbers = !self.settings.show_line_numbers;
                UiRequest::None
            }
            Command::ToggleWhitespace => {
                self.settings.show_whitespace = !self.settings.show_whitespace;
                let state = if self.settings.show_whitespace {
                    "ON"
                } else {
                    "OFF"
                };
                self.set_status(format!("Whitespace Visibility: {state}"));
                UiRequest::None
            }
            Command::ZoomIn => {
                self.zoom_delta = (self.zoom_delta + 1.5).min(30.0);
                self.set_status(format!("Font size: {:.0}px", self.effective_font_size()));
                UiRequest::None
            }
            Command::ZoomOut => {
                self.zoom_delta = (self.zoom_delta - 1.5).max(-6.0);
                self.set_status(format!("Font size: {:.0}px", self.effective_font_size()));
                UiRequest::None
            }
            Command::ZoomReset => {
                self.zoom_delta = 0.0;
                self.set_status(format!("Font size: {:.0}px", self.effective_font_size()));
                UiRequest::None
            }
            Command::OpenCommandPalette => {
                self.open_palette(PaletteMode::Commands);
                UiRequest::None
            }
            Command::OpenUserSettings => {
                self.open_file(user_settings_path());
                UiRequest::None
            }
            Command::OpenDefaultSettings => {
                let id = self.next_doc_id;
                self.next_doc_id += 1;
                let doc = Document::new_readonly_buffer(
                    id,
                    "Default Settings (Read-Only)".into(),
                    DEFAULT_SETTINGS_JSON,
                    if self.settings.syntax_highlighting {
                        "JSON".into()
                    } else {
                        "Plain Text".into()
                    },
                    &self.settings,
                    &self.theme.syntax_theme_name,
                );
                self.documents.push(doc);
                let idx = self.documents.len() - 1;
                self.select_tab(idx);
                UiRequest::None
            }
            Command::OpenUserKeymap => {
                self.open_file(user_keymap_path());
                UiRequest::None
            }
            Command::ReloadConfig => {
                self.reload_config();
                UiRequest::None
            }
            Command::Quit => self.request_quit(),
        }
    }

    pub fn move_cursors(&mut self, dir: CursorMove, extend: bool, by_word: bool) {
        self.active_doc_mut().move_cursors(dir, extend, by_word);
    }

    pub fn type_text(&mut self, text: &str) {
        let overwrite = self.overwrite_mode;
        self.active_doc_mut().type_text(text, overwrite);
    }

    pub fn finish_save_as(&mut self, path: PathBuf) -> UiRequest {
        let trim = self.settings.trim_trailing_white_space_on_save;
        let auto_syntax = self.settings.syntax_highlighting;
        let theme_syn = self.theme.syntax_theme_name.clone();
        let res = self.documents[self.active_tab].save_as(
            path.clone(),
            trim,
            auto_syntax,
            &self.syntax_mgr,
            &theme_syn,
        );
        let cont = self.pending_close_after_save_as.take();
        match res {
            Ok(msg) => {
                self.record_recent(path);
                self.set_status(msg);
                if let Some(c) = cont {
                    let idx = self.active_tab;
                    self.force_close_tab(idx);
                    return self.continue_after_confirmed_close(c);
                }
                UiRequest::None
            }
            Err(e) => {
                self.set_status(e);
                UiRequest::None
            }
        }
    }
}

// --- Asynchronous / non-blocking background file loading, saving, and search ---

impl EditorState {
    fn should_load_async(&self, path: &std::path::Path) -> bool {
        if self.async_sink.is_none() {
            return false;
        }
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.len() >= ASYNC_LOAD_MIN_BYTES)
            .unwrap_or(false)
    }

    /// Create a placeholder tab for `canonical` and stream-load it on a background thread.
    fn open_file_async(&mut self, canonical: PathBuf) {
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let mut doc = Document::new_untitled(id, &self.settings, &self.theme.syntax_theme_name);
        doc.file_path = Some(canonical.clone());
        let title = doc.display_title();

        let replace_empty = self.documents.len() == 1
            && self.documents[0].file_path.is_none()
            && self.documents[0].title_override.is_none()
            && self.documents[0].buffer.is_empty()
            && !self.documents[0].is_dirty();
        let idx = if replace_empty {
            self.documents[0] = doc;
            0
        } else {
            self.documents.push(doc);
            self.documents.len() - 1
        };
        self.select_tab(idx);
        self.record_recent(canonical.clone());
        self.set_status(format!("Loading {title}..."));
        self.start_async_load(
            idx,
            canonical,
            AsyncLoadKind::InitialOpen {
                is_cli_target: false,
            },
            None,
        );
    }

    /// Start (or restart) a streaming background load for `self.documents[idx]`.
    pub fn start_async_load(
        &mut self,
        idx: usize,
        path: PathBuf,
        kind: AsyncLoadKind,
        forced_encoding: Option<EncodingId>,
    ) -> bool {
        let Some(sink) = self.async_sink.clone() else {
            return false;
        };
        if idx >= self.documents.len() {
            return false;
        }
        let request_id = self.next_request_id;
        self.next_request_id += 1;

        let cancel = Arc::new(AtomicBool::new(false));
        let doc = &mut self.documents[idx];
        let prev_read_only = match doc.loading.take() {
            // Restarting: cancel the previous load and keep its original read-only flag
            Some(old) => {
                old.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                old.prev_read_only
            }
            None => doc.read_only,
        };
        doc.read_only = true;
        doc.loading = Some(LoadingState {
            request_id,
            kind,
            bytes_read: 0,
            total_bytes: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
            cancel: cancel.clone(),
            prev_read_only,
        });
        let doc_id = doc.id;

        async_io::spawn_file_load(
            doc_id,
            request_id,
            path,
            kind,
            forced_encoding,
            self.settings.fallback_encoding_id(),
            self.settings.default_line_ending_id(),
            self.settings.large_file_threshold_mb,
            self.settings.detect_indentation,
            cancel,
            sink,
        );
        true
    }

    /// Reload `self.documents[idx]` from disk (background when large and a sink is attached).
    fn reload_doc_idx(&mut self, idx: usize, settings: &Settings) -> Result<String, String> {
        if idx >= self.documents.len() {
            return Err("No such tab".into());
        }
        let Some(path) = self.documents[idx].file_path.clone() else {
            return Err("Buffer has no file on disk".into());
        };
        if self.should_load_async(&path) {
            self.start_async_load(idx, path, AsyncLoadKind::Reload, None);
            return Ok("Reloading from disk...".into());
        }
        self.documents[idx].reload_from_disk(settings)
    }

    /// Reopen the active tab with a specific encoding (background when large).
    pub fn reopen_active_with_encoding(&mut self, enc: EncodingId) {
        let idx = self.active_tab;
        if let Some(path) = self.documents[idx].file_path.clone() {
            if self.should_load_async(&path) {
                self.start_async_load(idx, path, AsyncLoadKind::ReopenWithEncoding(enc), Some(enc));
                self.set_status(format!("Reopening as {}...", enc.short_name()));
                return;
            }
        }
        let eol = self.settings.default_line_ending_id();
        match self.active_doc_mut().reopen_with_encoding(enc, eol) {
            Ok(msg) => self.set_status(msg),
            Err(e) => self.set_status(e),
        }
    }

    /// Snapshot `self.documents[idx]` in $O(1)$ and write it to disk on a background thread.
    pub fn start_async_save(&mut self, idx: usize) {
        let Some(sink) = self.async_sink.clone() else {
            return;
        };
        if idx >= self.documents.len() {
            return;
        }
        let trim = self.settings.trim_trailing_white_space_on_save;
        let save_id = self.next_save_id;
        self.next_save_id += 1;
        let (doc_id, enc, eol) = {
            let d = &self.documents[idx];
            (d.id, d.encoding, d.line_ending)
        };
        match self.documents[idx].prepare_async_save(trim, save_id) {
            Ok(Some((rope, path, state_id))) => {
                async_io::spawn_file_save(
                    doc_id, save_id, rope, path, state_id, enc, eol, false, sink,
                );
                self.set_status("Saving...");
            }
            Ok(None) => self.set_status("Save queued (previous save still in progress)"),
            Err(e) => self.set_status(e),
        }
    }

    /// Cached Smart Highlighting matches for the active selection. Small buffers are scanned
    /// inline; large buffers are scanned by the background worker and appear once ready.
    pub fn smart_highlights(&mut self) -> Vec<SearchMatch> {
        let doc = &self.documents[self.active_tab];
        let eligible = !doc.is_large_file && doc.selections.len() == 1 && {
            let sel = doc.selections.primary();
            !sel.is_empty() && sel.len() <= 128
        };
        let selected = if eligible {
            let sel = doc.selections.primary();
            let text = doc.buffer.slice_to_string(sel.start(), sel.end());
            if text.trim().is_empty() || text.contains('\n') {
                None
            } else {
                Some(text)
            }
        } else {
            None
        };
        let Some(token) = selected else {
            if self.smart.requested_key.is_some() {
                self.search_worker.cancel_smart();
                self.smart = SmartState::default();
            }
            return Vec::new();
        };

        let sel = doc.selections.primary();
        let key = (doc.id, doc.version, sel.start(), sel.end());
        if self.smart.ready_key == Some(key) {
            return self.smart.matches.clone();
        }
        if self.async_sink.is_none() || doc.buffer.len_bytes() < ASYNC_SMART_MIN_BYTES {
            // Small buffer: scan inline, once per text/selection change
            self.smart.matches =
                search::find_smart_highlights(&doc.buffer, &doc.selections, doc.is_large_file);
            self.smart.requested_key = Some(key);
            self.smart.ready_key = Some(key);
            return self.smart.matches.clone();
        }
        if self.smart.requested_key != Some(key) {
            let job = SmartHighlightJob {
                generation: 0,
                doc_id: doc.id,
                doc_version: doc.version,
                rope: doc.buffer.rope().clone(),
                selection: (sel.start(), sel.end()),
                whole_word: token.chars().all(TextBuffer::is_word_char),
                token,
                sink: self.async_sink.clone().unwrap(),
            };
            self.search_worker.submit_smart(job);
            self.smart.requested_key = Some(key);
            self.smart.ready_key = None;
            self.smart.matches.clear();
        }
        Vec::new()
    }

    /// Apply a completion/progress notification from a background worker.
    /// Returns `true` when the active cursor should be scrolled into view.
    pub fn apply_async_event(&mut self, ev: AsyncEvent) -> bool {
        match ev {
            AsyncEvent::FileLoadProgress {
                doc_id,
                request_id,
                bytes_read,
                total_bytes,
            } => {
                if let Some(doc) = self.documents.iter_mut().find(|d| d.id == doc_id) {
                    if let Some(l) = doc.loading.as_mut() {
                        if l.request_id == request_id {
                            l.bytes_read = bytes_read;
                            l.total_bytes = total_bytes.max(1);
                        }
                    }
                }
                false
            }
            AsyncEvent::FileLoaded {
                doc_id,
                request_id,
                path,
                kind,
                outcome,
            } => self.on_file_loaded(doc_id, request_id, path, kind, outcome),
            AsyncEvent::FileSaved {
                doc_id,
                save_id,
                path,
                saved_state_id,
                result,
                ..
            } => {
                self.on_file_saved(doc_id, save_id, path, saved_state_id, result);
                false
            }
            AsyncEvent::SearchCompleted {
                generation,
                doc_id,
                doc_version,
                result,
            } => {
                if !self.find.searching || generation != self.find.pending_gen {
                    return false;
                }
                let doc = &self.documents[self.active_tab];
                if doc.id != doc_id || doc.version != doc_version {
                    return false;
                }
                self.find.searching = false;
                match result {
                    Ok(matches) => {
                        self.find.regex_error = None;
                        self.set_find_results(matches);
                    }
                    Err(e) => {
                        self.find.regex_error = Some(e);
                        self.find.matches.clear();
                        self.find.current_match = None;
                    }
                }
                false
            }
            AsyncEvent::SmartHighlightsCompleted {
                doc_id,
                doc_version,
                selection,
                matches,
                ..
            } => {
                let key = (doc_id, doc_version, selection.0, selection.1);
                if self.smart.requested_key == Some(key) {
                    self.smart.ready_key = Some(key);
                    self.smart.matches = matches;
                }
                false
            }
        }
    }

    fn on_file_loaded(
        &mut self,
        doc_id: u64,
        request_id: u64,
        path: PathBuf,
        kind: AsyncLoadKind,
        outcome: Result<LoadedFilePayload, LoadFailure>,
    ) -> bool {
        let Some(idx) = self.documents.iter().position(|d| d.id == doc_id) else {
            return false;
        };
        let current = self.documents[idx]
            .loading
            .as_ref()
            .map(|l| l.request_id == request_id)
            .unwrap_or(false);
        if !current {
            return false;
        }
        let loading = self.documents[idx].loading.take().unwrap();
        self.documents[idx].read_only = loading.prev_read_only;
        let is_initial = matches!(kind, AsyncLoadKind::InitialOpen { .. });

        match outcome {
            Err(LoadFailure::Cancelled) => false,
            Err(LoadFailure::NotFound) => {
                self.set_status(format!("File not found: {}", path.display()));
                if is_initial {
                    self.force_close_tab(idx);
                }
                false
            }
            Err(LoadFailure::Error(e)) => {
                self.set_status(format!("Open failed: {e}"));
                if is_initial {
                    self.force_close_tab(idx);
                }
                false
            }
            Ok(payload) => {
                self.finish_load(idx, path, kind, payload);
                idx == self.active_tab
            }
        }
    }

    fn finish_load(
        &mut self,
        idx: usize,
        path: PathBuf,
        kind: AsyncLoadKind,
        p: LoadedFilePayload,
    ) {
        let threshold = self
            .settings
            .large_file_threshold_mb
            .saturating_mul(1024 * 1024);
        let is_large = threshold > 0 && p.disk_size_bytes >= threshold;
        let is_initial = matches!(kind, AsyncLoadKind::InitialOpen { .. });
        let theme_syn = self.theme.syntax_theme_name.clone();
        let syntax_enabled = self.settings.syntax_highlighting;
        let detect_indent = self.settings.detect_indentation;
        let word_wrap_default = self.settings.word_wrap;

        let syntax_name = if is_initial {
            Some(if is_large || !syntax_enabled {
                "Plain Text".to_string()
            } else {
                self.syntax_mgr.detect_syntax(Some(&path), &p.head_sample)
            })
        } else {
            None
        };

        let doc = &mut self.documents[idx];
        let prev_pos = doc.buffer.char_to_line_col(doc.selections.primary().head);
        let is_reload = matches!(kind, AsyncLoadKind::Reload);
        let had_errors = p.had_decode_errors;
        let enc = p.encoding;
        let eol = p.line_ending;

        if is_reload {
            doc.replace_with_disk_content(p.buffer);
        } else {
            doc.buffer = p.buffer;
        }
        doc.encoding = enc;
        doc.line_ending = eol;
        doc.disk_size_bytes = p.disk_size_bytes;
        doc.last_mtime = p.mtime;
        doc.externally_modified = false;
        doc.is_large_file = is_large;
        if is_large {
            doc.word_wrap = false;
        } else if is_initial {
            doc.word_wrap = word_wrap_default;
        }
        if is_initial && detect_indent && !is_large {
            if let Some((spaces, size)) = p.detected_indent {
                doc.insert_spaces = spaces;
                doc.tab_size = size;
            }
        }
        if let Some(name) = syntax_name {
            doc.set_syntax(name, &theme_syn);
        }
        if !is_reload {
            doc.history.clear();
        }
        doc.syntax_cache.invalidate_from(0);
        doc.wrap_index.get_mut().invalidate_from(0);
        doc.version += 1;

        let pos = if let Some((line, col)) = doc.pending_goto.take() {
            let l0 = line.saturating_sub(1);
            let c0 = col.unwrap_or(1).saturating_sub(1);
            doc.buffer.line_col_to_char(l0, c0)
        } else if is_initial {
            0
        } else {
            doc.buffer.line_col_to_char(prev_pos.0, prev_pos.1)
        };
        doc.selections = SelectionSet::single(pos);
        let title = doc.display_title();
        let large = doc.is_large_file;
        self.find.invalidate();

        let msg = match kind {
            AsyncLoadKind::InitialOpen { .. } => format!(
                "Opened {title} ({}, {}{})",
                enc.short_name(),
                eol.display_name(),
                if large { ", Large File Mode" } else { "" }
            ),
            AsyncLoadKind::Reload => format!("Reloaded ({})", enc.short_name()),
            AsyncLoadKind::ReopenWithEncoding(_) => {
                if had_errors {
                    format!(
                        "Reopened as {} (contains replacement characters)",
                        enc.short_name()
                    )
                } else {
                    format!("Reopened as {}", enc.short_name())
                }
            }
        };
        self.set_status(msg);
    }

    fn on_file_saved(
        &mut self,
        doc_id: u64,
        save_id: u64,
        path: PathBuf,
        saved_state_id: u64,
        result: Result<async_io::SavedFileMeta, String>,
    ) {
        let Some(idx) = self.documents.iter().position(|d| d.id == doc_id) else {
            return;
        };
        if self.documents[idx].saving != Some(save_id) {
            return;
        }
        let mut reload_cfg = false;
        let msg;
        {
            let doc = &mut self.documents[idx];
            doc.saving = None;
            match result {
                Ok(meta) => {
                    doc.history.complete_async_save(saved_state_id);
                    doc.last_mtime = meta.mtime;
                    doc.disk_size_bytes = meta.bytes_written;
                    doc.externally_modified = false;
                    msg = if meta.had_unrepresentable {
                        format!(
                            "Saved as {} (warning: some chars were unrepresentable)",
                            doc.encoding.short_name()
                        )
                    } else {
                        format!(
                            "Saved ({}, {})",
                            doc.encoding.short_name(),
                            doc.line_ending.display_name()
                        )
                    };
                    reload_cfg = path == user_settings_path() || path == user_keymap_path();
                }
                Err(e) => {
                    doc.history.clear_pending_async_save(saved_state_id);
                    msg = e;
                }
            }
        }
        self.set_status(msg);
        if reload_cfg {
            self.reload_config();
        }
        if self.documents[idx].save_queued {
            self.documents[idx].save_queued = false;
            self.start_async_save(idx);
        }
    }
}
