//! Find & Replace, the "In Selection" scope, and Smart Highlighting.

use std::sync::Arc;

use crate::async_io::{FindSearchJob, SmartHighlightJob};
use crate::buffer::TextBuffer;
use crate::config::Command;
use crate::search::{self, SearchMatch};
use crate::selection::Selection;

use super::{EditorState, FindFocus, SmartState, ASYNC_SMART_MIN_BYTES};

impl EditorState {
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
                self.find.clear_matches();
                self.find.searching = false;
            }
            return;
        }
        self.sync_find_scope();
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
            self.find.clear_matches();
        }
        if self.find.find_input.text.is_empty() {
            self.search_worker.cancel_find();
            self.find.searching = false;
            self.find.regex_error = None;
            self.find.clear_matches();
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

    pub(super) fn set_find_results(&mut self, matches: Vec<SearchMatch>) {
        let doc = &self.documents[self.active_tab];
        let caret = doc.selections.primary().start();
        self.find.current_match = matches
            .iter()
            .position(|m| m.start == caret && m.end == doc.selections.primary().end())
            .or_else(|| search::find_next_index(&matches, caret, self.find.options.wrap_around));
        self.find.matches = Arc::new(matches);
    }

    /// Keep the "In Selection" ranges pointing at the same text: shift them through edits made
    /// since they were captured, or turn the option off when that's no longer possible (another
    /// tab, or the text was replaced wholesale).
    pub(super) fn sync_find_scope(&mut self) {
        let Some((scope_doc_id, scope_version)) = self.find.scope_doc else {
            return;
        };
        let doc = &self.documents[self.active_tab];
        if doc.id == scope_doc_id && doc.version == scope_version {
            return;
        }
        let deltas = if doc.id == scope_doc_id {
            doc.edits_since(scope_version)
        } else {
            None
        };
        let (Some(deltas), Some(ranges)) = (deltas, self.find.scope_ranges.as_mut()) else {
            self.find.clear_scope();
            self.find.invalidate();
            return;
        };
        for (start, end) in ranges.iter_mut() {
            for d in &deltas {
                *start = d.map(*start, false);
                *end = d.map(*end, true);
            }
        }
        self.find.scope_doc = Some((doc.id, doc.version));
    }

    /// Synchronous refresh (used by Find Next/Prev, Replace, Find All which need results now).
    pub fn refresh_find_matches_blocking(&mut self) {
        if !self.find.visible && self.find.find_input.text.is_empty() {
            self.find.clear_matches();
            return;
        }
        self.sync_find_scope();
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
                self.find.matches = Arc::new(matches);
            }
            Err(e) => {
                self.find.regex_error = Some(e);
                self.find.clear_matches();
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
                let ranges = doc
                    .selections
                    .selections()
                    .iter()
                    .filter(|s| !s.is_empty())
                    .map(|s| (s.start(), s.end()))
                    .collect();
                self.find.set_scope(doc, Some(ranges));
            } else if sel_text.chars().count() <= 256 {
                self.find.clear_scope();
                self.find.find_input.set_text(sel_text);
            }
        } else {
            self.find.clear_scope();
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
            let ranges = (!ranges.is_empty()).then_some(ranges);
            self.find.set_scope(doc, ranges);
        } else {
            self.find.clear_scope();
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
        let sel = self.active_doc().selections.primary();
        // Already on an empty match (`^`, `$`): it would be found again and again
        let on_empty_match = sel.is_empty()
            && self
                .find
                .matches
                .iter()
                .any(|m| m.start == m.end && m.start == sel.end());
        let from = sel.end() + usize::from(on_empty_match);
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
            let scopes = if self.find.options.in_selection {
                self.find.scope_ranges.as_deref()
            } else {
                None
            };
            match search::compute_replacements(
                &self.active_doc().buffer,
                &[m],
                &self.find.find_input.text,
                &self.find.replace_input.text,
                &self.find.options,
                scopes,
            )
            .map(|mut reps| reps.remove(0))
            {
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
        self.sync_find_scope();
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
        let replacements = match search::compute_replacements(
            &self.active_doc().buffer,
            &matches,
            &self.find.find_input.text,
            &self.find.replace_input.text,
            &self.find.options,
            scopes,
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
        let undo = self
            .keymap
            .shortcut_label(Command::Undo)
            .unwrap_or("Undo")
            .to_string();
        self.set_status(format!("Replaced {count} occurrences ({undo} to undo all)"));
    }

    /// Cached Smart Highlighting matches for the active selection. Small buffers are scanned
    /// inline; large buffers are scanned by the background worker and appear once ready.
    pub fn smart_highlights(&mut self) -> Arc<Vec<SearchMatch>> {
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
            return Arc::default();
        };

        let sel = doc.selections.primary();
        let key = (doc.id, doc.version, sel.start(), sel.end());
        if self.smart.ready_key == Some(key) {
            return self.smart.matches.clone();
        }
        if self.async_sink.is_none() || doc.buffer.len_bytes() < ASYNC_SMART_MIN_BYTES {
            // Small buffer: scan inline, once per text/selection change
            self.smart.matches = Arc::new(search::find_smart_highlights(
                &doc.buffer,
                &doc.selections,
                doc.is_large_file,
            ));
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
            self.smart.matches = Arc::default();
        }
        Arc::default()
    }
}
