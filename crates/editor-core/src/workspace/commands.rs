//! Dispatch of keymap / menu / palette commands.

use crate::config::{user_keymap_path, user_settings_path, Command, DEFAULT_SETTINGS_JSON};
use crate::document::{Document, SaveTarget};

use super::{EditorState, PaletteMode, UiRequest};

impl EditorState {
    pub fn execute_command(&mut self, cmd: Command) -> UiRequest {
        match cmd {
            Command::NewTab => {
                self.new_tab();
                UiRequest::None
            }
            Command::OpenFile => UiRequest::OpenFileDialog,
            Command::Save => {
                let idx = self.active_tab;
                self.save_doc(idx, SaveTarget::Current, None)
            }
            Command::SaveAs => UiRequest::SaveAsDialog,
            Command::SaveAll => {
                self.save_all();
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
}
