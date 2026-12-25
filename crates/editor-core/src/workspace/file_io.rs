//! Saving, and loading files on background threads; applying background results.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::async_io::{self, AsyncEvent, AsyncLoadKind, LoadFailure, LoadedFilePayload};
use crate::config::{user_keymap_path, user_settings_path, Settings};
use crate::document::{Document, LoadingState, SaveError, SaveTarget, SaveTicket};
use crate::encoding::EncodingId;

use super::{
    CloseContinuation, ConfirmAction, ConfirmCloseState, EditorState, UiRequest,
    ASYNC_LOAD_MIN_BYTES,
};

/// `path` without symlinks, so that one file never gets two tabs. The file may not exist yet.
pub(super) fn resolve(path: PathBuf) -> PathBuf {
    if let Ok(real) = path.canonicalize() {
        return real;
    }
    match (path.parent().map(Path::canonicalize), path.file_name()) {
        (Some(Ok(dir)), Some(name)) => dir.join(name),
        _ => path,
    }
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

impl EditorState {
    /// The user picked `path` in the Save As dialog for the active tab.
    pub fn finish_save_as(&mut self, path: PathBuf) -> UiRequest {
        let doc_id = self.active_doc().id;
        self.finish_save_as_for(doc_id, path)
    }

    /// Like `finish_save_as`, for the tab the dialog was opened for: another one may have become
    /// active while the dialog was open.
    pub fn finish_save_as_for(&mut self, doc_id: u64, path: PathBuf) -> UiRequest {
        let then = self.pending_close_after_save_as.take();
        let Some(idx) = self.documents.iter().position(|d| d.id == doc_id) else {
            self.set_status("Not saved: the tab was closed");
            return UiRequest::None;
        };
        let path = resolve(path);
        self.save_doc(idx, SaveTarget::As(path), then)
    }

    /// Save every modified file that has a path.
    pub(super) fn save_all(&mut self) {
        let targets: Vec<usize> = (0..self.documents.len())
            .filter(|&i| {
                let d = &self.documents[i];
                d.is_dirty() && d.file_path.is_some() && d.loading.is_none()
            })
            .collect();
        let mut started = 0usize;
        let mut failure = None;
        for &idx in &targets {
            let title = self.documents[idx].display_title();
            match self.begin_save(idx, SaveTarget::Current, None) {
                Ok(_) | Err(SaveError::Queued) => started += 1,
                Err(e) => failure = Some(format!("{title}: {e}")),
            }
        }
        let summary = if self.async_sink.is_some() {
            format!("Saving {started} file(s)...")
        } else {
            let saved = targets
                .iter()
                .filter(|&&i| !self.documents[i].is_dirty())
                .count();
            format!("Saved {saved} file(s)")
        };
        self.set_status(match failure {
            Some(f) => format!("{summary} {f}"),
            None => summary,
        });
    }

    /// Save `documents[idx]` to `target`, on a background thread when a sink is attached.
    /// `then` runs once the document is saved and clean (close it, continue closing/quitting).
    /// Returns a request for the shell, e.g. a Save As dialog for a file without a path.
    pub fn save_doc(
        &mut self,
        idx: usize,
        target: SaveTarget,
        then: Option<CloseContinuation>,
    ) -> UiRequest {
        match self.begin_save(idx, target, then) {
            Ok(req) => req,
            Err(e) => {
                self.set_status(e);
                UiRequest::None
            }
        }
    }

    pub(super) fn begin_save(
        &mut self,
        idx: usize,
        target: SaveTarget,
        then: Option<CloseContinuation>,
    ) -> Result<UiRequest, SaveError> {
        if idx >= self.documents.len() {
            return Ok(UiRequest::None);
        }
        if let SaveTarget::WithEncoding(enc) = target {
            if let Some(msg) = self.documents[idx].set_encoding_if_untitled(enc) {
                self.set_status(msg);
                return Ok(UiRequest::None);
            }
        }
        let trim = self.settings.trim_trailing_white_space_on_save;
        let save_id = self.next_save_id;
        self.next_save_id += 1;
        let doc_id = self.documents[idx].id;
        match self.documents[idx].prepare_save(&target, trim, save_id) {
            Err(SaveError::NeedsSaveAs) => {
                self.select_tab(idx);
                self.pending_close_after_save_as = then;
                Ok(UiRequest::SaveAsDialog)
            }
            Err(e) => {
                if let (SaveError::Queued, Some(c)) = (&e, then) {
                    self.after_save.insert(doc_id, c);
                }
                Err(e)
            }
            Ok(job) => {
                if let Some(c) = then {
                    self.after_save.insert(doc_id, c);
                }
                if let Some(sink) = self.async_sink.clone() {
                    async_io::spawn_file_save(doc_id, job, sink);
                    self.set_status("Saving...");
                    Ok(UiRequest::None)
                } else {
                    let result = job.write();
                    Ok(self.complete_save(doc_id, &job.ticket, result))
                }
            }
        }
    }

    /// Record a finished save: status, Save As bookkeeping, config reload, a queued re-save, and
    /// whatever was waiting for this save (closing the tab, quitting).
    pub(super) fn complete_save(
        &mut self,
        doc_id: u64,
        ticket: &SaveTicket,
        result: Result<async_io::SavedFileMeta, String>,
    ) -> UiRequest {
        let Some(idx) = self.documents.iter().position(|d| d.id == doc_id) else {
            // The tab was closed meanwhile; a quit may still be waiting for this save
            return self.resume_quit_if_waiting();
        };
        if self.documents[idx].saving != Some(ticket.save_id) {
            return UiRequest::None;
        }
        let outcome = self.documents[idx].finish_save(ticket, result);
        let saved = outcome.is_ok();
        match outcome {
            Ok(msg) => self.set_status(msg),
            Err(e) => self.set_status(e),
        }
        if saved {
            if ticket.is_save_as {
                self.record_recent(ticket.path.clone());
                if self.settings.syntax_highlighting {
                    let doc = &self.documents[idx];
                    let head = doc
                        .buffer
                        .slice_to_string(0, doc.buffer.len_chars().min(2048));
                    let detected = self.syntax_mgr.detect_syntax(Some(&ticket.path), &head);
                    let theme_syn = self.theme.syntax_theme_name.clone();
                    self.documents[idx].set_syntax(detected, &theme_syn);
                }
            }
            if [user_settings_path(), user_keymap_path()]
                .iter()
                .any(|p| is_same_file(p, &ticket.path))
            {
                self.reload_config();
            }
        }

        if std::mem::take(&mut self.documents[idx].save_queued) {
            // Anything waiting stays queued behind this next save
            return match self.begin_save(idx, SaveTarget::Current, None) {
                Ok(req) => req,
                Err(e) => {
                    self.after_save.remove(&doc_id);
                    self.set_status(e);
                    UiRequest::None
                }
            };
        }

        let mut req = UiRequest::None;
        if let Some(then) = self.after_save.remove(&doc_id) {
            if saved && !self.documents[idx].is_dirty() {
                self.force_close_tab(idx);
                req = self.continue_after_confirmed_close(then);
            }
        }
        if req == UiRequest::None {
            req = self.resume_quit_if_waiting();
        }
        req
    }

    /// Retry a quit that was postponed because saves were running, once none are left.
    fn resume_quit_if_waiting(&mut self) -> UiRequest {
        if self.quit_after_saves && !self.any_save_in_flight() {
            self.request_quit()
        } else {
            UiRequest::None
        }
    }

    pub(super) fn should_load_async(&self, path: &std::path::Path) -> bool {
        if self.async_sink.is_none() {
            return false;
        }
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.len() >= ASYNC_LOAD_MIN_BYTES)
            .unwrap_or(false)
    }

    /// Create a placeholder tab for `canonical` and stream-load it on a background thread.
    pub(super) fn open_file_async(&mut self, canonical: PathBuf) {
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let mut doc = Document::new_untitled(id, &self.settings, &self.theme.syntax_theme_name);
        doc.file_path = Some(canonical.clone());
        let title = doc.display_title();

        let idx = self.insert_document(doc);
        self.record_recent(canonical.clone());
        self.set_status(format!("Loading {title}..."));
        self.start_async_load(idx, canonical, AsyncLoadKind::InitialOpen, None);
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
    pub(super) fn reload_doc_idx(
        &mut self,
        idx: usize,
        settings: &Settings,
    ) -> Result<String, String> {
        if idx >= self.documents.len() {
            return Err("No such tab".into());
        }
        let Some(path) = self.documents[idx].file_path.clone() else {
            return Err("Buffer has no file on disk".into());
        };
        if self.should_load_async(&path) {
            let chosen = self.documents[idx].chosen_encoding;
            self.start_async_load(idx, path, AsyncLoadKind::Reload, chosen);
            return Ok("Reloading from disk...".into());
        }
        self.documents[idx].reload_from_disk(settings)
    }

    /// Reopen the active tab with a specific encoding. Asks first when that would lose changes.
    pub fn reopen_active_with_encoding(&mut self, enc: EncodingId) {
        let doc = self.active_doc();
        if doc.file_path.is_some() && doc.is_dirty() {
            let mut dialog = ConfirmCloseState {
                tab_idx: self.active_tab,
                doc_title: doc.display_title(),
                selected_btn: 0,
                action: ConfirmAction::ReopenWithEncoding(enc),
            };
            // Enter has just picked the encoding: pressing it again must not discard anything
            dialog.selected_btn = dialog.buttons().len() - 1;
            self.palette.visible = false;
            self.confirm_close = Some(dialog);
            return;
        }
        self.reopen_discarding_changes(enc);
    }

    /// Reopen the active tab with a specific encoding (background when large).
    pub(super) fn reopen_discarding_changes(&mut self, enc: EncodingId) {
        self.find.invalidate();
        let idx = self.active_tab;
        if let Some(path) = self.documents[idx].file_path.clone() {
            if self.should_load_async(&path) {
                self.start_async_load(idx, path, AsyncLoadKind::ReopenWithEncoding(enc), Some(enc));
                self.set_status(format!("Reopening as {}...", enc.short_name()));
                return;
            }
        }
        let settings = self.settings.clone();
        match self.active_doc_mut().reopen_with_encoding(enc, &settings) {
            Ok(msg) => self.set_status(msg),
            Err(e) => self.set_status(e),
        }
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
                ticket,
                result,
            } => {
                let req = self.complete_save(doc_id, &ticket, result);
                if req != UiRequest::None {
                    self.pending_ui = Some(req);
                }
                false
            }
            AsyncEvent::DiskMtimes(mtimes) => {
                self.disk_check_in_flight = false;
                self.apply_disk_mtimes(mtimes);
                false
            }
            AsyncEvent::SessionSaved(result) => {
                if let Err(e) = self.session_writer.commit(result) {
                    self.set_status(format!("Could not back up unsaved changes: {e}"));
                }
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
                        self.find.clear_matches();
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
                    self.smart.matches = Arc::new(matches);
                }
                false
            }
        }
    }

    pub(super) fn on_file_loaded(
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
        let is_initial = kind == AsyncLoadKind::InitialOpen;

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

    pub(super) fn finish_load(
        &mut self,
        idx: usize,
        path: PathBuf,
        kind: AsyncLoadKind,
        p: LoadedFilePayload,
    ) {
        let syntax = (kind == AsyncLoadKind::InitialOpen)
            .then(|| Document::initial_syntax(&self.settings, &self.syntax_mgr, Some(&path), &p));
        let msg = self.documents[idx].apply_load(p, kind, &self.settings);
        if let Some(name) = syntax {
            let theme_syn = self.theme.syntax_theme_name.clone();
            self.documents[idx].set_syntax(name, &theme_syn);
        }
        self.find.invalidate();
        self.set_status(msg);
    }
}
