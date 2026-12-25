//! Tabs: opening, ordering, pinning, closing (with the unsaved-changes prompt) and quitting.

use std::path::PathBuf;
use std::sync::Arc;

use crate::buffer::TextBuffer;
use crate::document::{Document, SaveTarget};
use crate::encoding::{decode_bytes, detect_encoding, LineEnding};

use super::file_io::resolve;
use super::{
    CloseContinuation, ConfirmAction, ConfirmChoice, ConfirmCloseState, EditorState,
    IpcOpenRequest, UiRequest,
};

impl EditorState {
    pub(super) fn touch_mru(&mut self, doc_id: u64) {
        self.mru_order.retain(|&id| id != doc_id);
        self.mru_order.insert(0, doc_id);
    }

    pub(super) fn record_recent(&mut self, path: PathBuf) {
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

    /// Add `doc` as the active tab, taking the place of the window's only tab when that is an
    /// empty, untouched untitled buffer.
    pub(super) fn insert_document(&mut self, doc: Document) -> usize {
        let replace_empty = self.documents.len() == 1
            && self.documents[0].file_path.is_none()
            && self.documents[0].title_override.is_none()
            && self.documents[0].buffer.is_empty()
            && !self.documents[0].is_dirty();
        let idx = if replace_empty {
            let old_id = self.documents[0].id;
            self.mru_order.retain(|&id| id != old_id);
            self.documents[0] = doc;
            0
        } else {
            self.documents.push(doc);
            self.documents.len() - 1
        };
        self.select_tab(idx);
        idx
    }

    /// Show the Save / Don't Save / Cancel prompt for tab `idx`.
    pub(super) fn prompt_close(&mut self, idx: usize, continuation: CloseContinuation) {
        self.select_tab(idx);
        self.palette.visible = false;
        self.confirm_close = Some(ConfirmCloseState {
            tab_idx: idx,
            doc_title: self.documents[idx].display_title(),
            selected_btn: 0,
            action: ConfirmAction::Close(continuation),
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
                let info = doc.opened_message();
                self.insert_document(doc);
                self.record_recent(canonical);
                self.set_status(info);
            }
            Err(e) => {
                self.set_status(format!("Open failed: {e}"));
            }
        }
    }

    /// Open a CLI/IPC file path (creating an unsaved buffer targeting `path` if it doesn't exist yet)
    /// and jump to optional `line` / `col`. Returns whether its tab is now the active one; `false`
    /// means the file couldn't be opened.
    pub fn open_cli_target(
        &mut self,
        path: PathBuf,
        line: Option<usize>,
        col: Option<usize>,
    ) -> bool {
        if path.exists() {
            let canonical = path.canonicalize().unwrap_or(path);
            self.open_file(canonical.clone());
            // Only jump if the file actually opened (a failed open leaves another tab active)
            let opened = self.active_doc().file_path.as_ref() == Some(&canonical);
            if let (true, Some(l)) = (opened, line) {
                self.active_doc_mut().go_to_line_col(l, col);
            }
            return opened;
        }

        let path = resolve(path);
        if let Some(idx) = self
            .documents
            .iter()
            .position(|d| d.file_path.as_ref() == Some(&path))
        {
            self.select_tab(idx);
            if let Some(l) = line {
                self.active_doc_mut().go_to_line_col(l, col);
            }
            return true;
        }

        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let mut doc = Document::new_untitled(id, &self.settings, &self.theme.syntax_theme_name);
        doc.file_path = Some(path.clone());
        if self.settings.syntax_highlighting {
            let detected = self.syntax_mgr.detect_syntax(Some(&path), "");
            doc.set_syntax(detected, &self.theme.syntax_theme_name);
        }
        self.insert_document(doc);
        true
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

        let line_count = doc.buffer.len_lines();
        self.insert_document(doc);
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
        let nothing_requested = req.files.is_empty() && req.stdin_bytes.is_none();
        for (path, line, col) in req.files {
            // Never wait on whatever tab happens to be active when the file didn't open
            let opened = self.open_cli_target(path, line, col);
            if let (true, Some(tok)) = (opened, &wait_token) {
                self.active_doc_mut().wait_tokens.push(tok.clone());
            }
        }
        if let Some(ref bytes) = req.stdin_bytes {
            self.open_stdin_bytes(bytes);
            if let Some(ref tok) = wait_token {
                self.active_doc_mut().wait_tokens.push(tok.clone());
            }
        }
        if nothing_requested {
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

    pub(super) fn doc_needs_save_prompt(doc: &Document) -> bool {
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
        // Tabs after the closed one moved left: keep pointing at the same documents
        if idx < self.active_tab {
            self.active_tab -= 1;
        }
        match self.confirm_close {
            Some(ref dlg) if dlg.tab_idx == idx => self.confirm_close = None,
            Some(ref mut dlg) if dlg.tab_idx > idx => dlg.tab_idx -= 1,
            _ => {}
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
            self.prompt_close(idx, CloseContinuation::SingleTab);
        } else {
            self.force_close_tab(idx);
        }
    }

    pub(super) fn close_doc_ids_batch(&mut self, mut doc_ids: Vec<u64>) {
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
                self.prompt_close(idx, CloseContinuation::CloseDocIds(remaining_dirty));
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
            self.prompt_close(dirty_idx, CloseContinuation::CloseAll);
        }
    }

    pub fn request_quit(&mut self) -> UiRequest {
        if self.any_save_in_flight() {
            // Retried by `complete_save` once the last save finishes
            self.quit_after_saves = true;
            self.set_status("Waiting for save to finish before quitting...");
            return UiRequest::None;
        }
        self.quit_after_saves = false;
        if !self.can_exit_without_prompt() {
            if let Some(dirty_idx) = self.documents.iter().position(Self::doc_needs_save_prompt) {
                self.prompt_close(dirty_idx, CloseContinuation::QuitEditor);
                return UiRequest::None;
            }
        }
        UiRequest::Quit
    }

    pub(super) fn continue_after_confirmed_close(
        &mut self,
        continuation: CloseContinuation,
    ) -> UiRequest {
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
        let continuation = match dialog.action {
            ConfirmAction::Close(c) => c,
            ConfirmAction::ReopenWithEncoding(enc) => {
                if choice == ConfirmChoice::DontSave {
                    self.select_tab(idx);
                    self.reopen_discarding_changes(enc);
                }
                return UiRequest::None;
            }
        };

        match choice {
            ConfirmChoice::Cancel => UiRequest::None,
            ConfirmChoice::DontSave => {
                self.force_close_tab(idx);
                self.continue_after_confirmed_close(continuation)
            }
            ConfirmChoice::Save => {
                // The tab closes (and the close/quit continues) once the save has succeeded
                self.select_tab(idx);
                self.save_doc(idx, SaveTarget::Current, Some(continuation))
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
}
