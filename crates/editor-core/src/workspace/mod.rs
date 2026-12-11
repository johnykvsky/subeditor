//! Editor state shared by the GUI: open documents, tabs, Find, palette, and background work.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::async_io::{AsyncEvent, AsyncLoadKind, AsyncSink, BackgroundSearchWorker};
use crate::config::{config_dir, ensure_and_load_settings, Command, KeyStroke, Keymap, Settings};
use crate::document::{CursorMove, Document};
use crate::encoding::{EncodingId, LineEnding};
use crate::search::{SearchMatch, SearchOptions};
use crate::session;
use crate::syntax::{SyntaxManager, UiTheme};

mod commands;
mod file_io;
mod find;
mod palette;
mod tabs;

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
    pub matches: Arc<Vec<SearchMatch>>,
    pub current_match: Option<usize>,
    pub regex_error: Option<String>,
    pub find_history: Vec<String>,
    pub replace_history: Vec<String>,
    pub find_hist_pos: Option<usize>,
    pub replace_hist_pos: Option<usize>,
    pub scope_ranges: Option<Vec<(usize, usize)>>,
    /// `(doc id, doc version)` that `scope_ranges` refer to.
    scope_doc: Option<(u64, u64)>,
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
            matches: Arc::default(),
            current_match: None,
            regex_error: None,
            find_history: Vec::new(),
            replace_history: Vec::new(),
            find_hist_pos: None,
            replace_hist_pos: None,
            scope_ranges: None,
            scope_doc: None,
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

    fn clear_matches(&mut self) {
        self.matches = Arc::default();
        self.current_match = None;
    }

    /// Search only `ranges` of `doc` (or everywhere when `None`).
    fn set_scope(&mut self, doc: &Document, ranges: Option<Vec<(usize, usize)>>) {
        self.scope_doc = ranges.as_ref().map(|_| (doc.id, doc.version));
        self.scope_ranges = ranges;
    }

    /// Turn off "In Selection" and forget its ranges.
    fn clear_scope(&mut self) {
        self.options.in_selection = false;
        self.scope_ranges = None;
        self.scope_doc = None;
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
    /// What to do once a document (by id) has been saved, e.g. close it and continue quitting.
    after_save: HashMap<u64, CloseContinuation>,
    /// Quit was requested while saves were running; retry once they finish.
    quit_after_saves: bool,
    /// A background check of file timestamps is running.
    disk_check_in_flight: bool,
    /// A request raised by background work, for the shell to pick up via `take_ui_request`.
    pending_ui: Option<UiRequest>,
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
    matches: Arc<Vec<SearchMatch>>,
}

impl EditorState {
    pub fn new(cli_files: &[(PathBuf, Option<usize>, Option<usize>)]) -> Self {
        Self::new_with_options(cli_files, true)
    }

    pub fn new_with_options(
        cli_files: &[(PathBuf, Option<usize>, Option<usize>)],
        restore_session: bool,
    ) -> Self {
        Self::new_with_sink(cli_files, restore_session, None)
    }

    /// With a `sink`, file loads, saves, searches and session backups run in the background,
    /// including restored session tabs for large files.
    pub fn new_with_sink(
        cli_files: &[(PathBuf, Option<usize>, Option<usize>)],
        restore_session: bool,
        sink: Option<AsyncSink>,
    ) -> Self {
        let (settings, settings_err) = ensure_and_load_settings();
        let (keymap, keymap_err) = Keymap::load_with_user_overrides();
        let theme = UiTheme::by_name(&settings.theme);
        let syntax_mgr = SyntaxManager::new();
        let mut next_doc_id = 1u64;

        let restored = if restore_session {
            session::load_session(
                &mut next_doc_id,
                &settings,
                &syntax_mgr,
                &theme.syntax_theme_name,
                sink.is_some(),
            )
        } else {
            session::RestoredSession::default()
        };
        let session::RestoredSession {
            mut documents,
            mut active_tab,
            recent_files,
            deferred_loads,
        } = restored;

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

        let mut state = Self {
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
            after_save: HashMap::new(),
            quit_after_saves: false,
            disk_check_in_flight: false,
            pending_ui: None,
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
        };
        if let Some(sink) = sink {
            state.set_async_sink(sink);
            for id in deferred_loads {
                if let Some(idx) = state.documents.iter().position(|d| d.id == id) {
                    if let Some(path) = state.documents[idx].file_path.clone() {
                        state.start_async_load(idx, path, AsyncLoadKind::InitialOpen, None);
                    }
                }
            }
        }
        state
    }

    /// A request raised by background work (e.g. quit once a save finished), if any.
    pub fn take_ui_request(&mut self) -> Option<UiRequest> {
        self.pending_ui.take()
    }

    /// A background session backup is being written.
    pub fn session_backup_in_flight(&self) -> bool {
        self.session_writer.is_in_flight()
    }

    pub fn any_save_in_flight(&self) -> bool {
        self.documents.iter().any(|d| d.saving.is_some())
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

    /// Last-resort backup after a crash: the Hot Exit session when this window keeps one,
    /// otherwise each unsaved buffer as a file under `recovery/` in the config directory.
    /// Returns the recovery files written.
    pub fn emergency_backup(&mut self) -> Result<Vec<PathBuf>, String> {
        if self.persists_session && self.settings.hot_exit && self.save_session().is_ok() {
            return Ok(Vec::new());
        }
        let dir = config_dir().join("recovery");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut written = Vec::new();
        for doc in self.documents.iter().filter(|d| d.is_dirty()) {
            let name: String = doc
                .display_title()
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || ".-_".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let path = dir.join(format!("{stamp}_{}_{name}", doc.id));
            let result = std::fs::File::create(&path)
                .and_then(|f| doc.buffer.rope().write_to(std::io::BufWriter::new(f)));
            match result {
                Ok(()) => written.push(path),
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
        Ok(written)
    }

    /// Periodic crash protection: save the session if tabs or their contents changed. With a
    /// sink the files are written on a background thread.
    pub fn autosave_session(&mut self) {
        if !self.persists_session || !self.settings.hot_exit {
            return;
        }
        if self.session_writer.is_in_flight()
            || !self
                .session_writer
                .has_changes(&self.documents, self.active_tab)
        {
            return;
        }
        let Some(sink) = self.async_sink.clone() else {
            if let Err(e) = self.save_session() {
                self.set_status(e);
            }
            return;
        };
        match self.session_writer.prepare_background(
            &config_dir(),
            &self.documents,
            self.active_tab,
            &self.recent_files,
            true,
        ) {
            Ok(job) => {
                std::thread::spawn(move || sink(AsyncEvent::SessionSaved(job.run())));
            }
            Err(e) => self.set_status(format!("Could not back up unsaved changes: {e}")),
        }
    }

    /// `true` when exiting now cannot lose unsaved text: it is either backed up or there is none.
    pub fn can_exit_without_prompt(&self) -> bool {
        (self.persists_session && self.settings.hot_exit && !self.session_writer.last_save_failed())
            || !self.documents.iter().any(Self::doc_needs_save_prompt)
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

    /// Look for files changed on disk by other programs: unmodified tabs reload, modified ones
    /// are flagged. With a sink the file timestamps are read on a worker thread (a stalled network
    /// mount can't freeze the UI) and results arrive as `AsyncEvent::DiskMtimes`; returns `true`
    /// only when something changed synchronously.
    pub fn check_external_modifications(&mut self) -> bool {
        let files: Vec<(u64, PathBuf)> = self
            .documents
            .iter()
            .filter(|d| d.loading.is_none() && d.saving.is_none())
            .filter_map(|d| d.file_path.clone().map(|p| (d.id, p)))
            .collect();
        if let Some(sink) = self.async_sink.clone() {
            // At most one check at a time, so a hung mount can't pile up threads
            if !self.disk_check_in_flight && !files.is_empty() {
                self.disk_check_in_flight = true;
                crate::async_io::spawn_disk_check(files, sink);
            }
            return false;
        }
        let mtimes = files
            .into_iter()
            .filter_map(|(id, p)| {
                let mtime = std::fs::metadata(p).and_then(|m| m.modified()).ok()?;
                Some((id, mtime))
            })
            .collect();
        self.apply_disk_mtimes(mtimes)
    }

    /// Act on fresh disk timestamps. Returns `true` if any file changed.
    fn apply_disk_mtimes(&mut self, mtimes: Vec<(u64, std::time::SystemTime)>) -> bool {
        let mut any_changed = false;
        let settings = self.settings.clone();
        for (doc_id, mtime) in mtimes {
            let Some(idx) = self.documents.iter().position(|d| d.id == doc_id) else {
                continue;
            };
            let doc = &self.documents[idx];
            // Busy since the check started: its own completion records the new state
            if doc.loading.is_some() || doc.saving.is_some() {
                continue;
            }
            if self.documents[idx].note_disk_mtime(mtime) {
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

    pub fn move_cursors(&mut self, dir: CursorMove, extend: bool, by_word: bool) {
        self.active_doc_mut().move_cursors(dir, extend, by_word);
    }

    pub fn type_text(&mut self, text: &str) {
        let overwrite = self.overwrite_mode;
        self.active_doc_mut().type_text(text, overwrite);
    }
}
