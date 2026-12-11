//! Command palette and the pickers built on it (encodings, syntax, theme, recent files, go to line).

use crate::config::{fuzzy_match, Command};
use crate::document::SaveTarget;
use crate::encoding::{EncodingId, LineEnding};
use crate::syntax::UiTheme;

use super::{EditorState, PaletteAction, PaletteItem, PaletteMode, UiRequest};

impl EditorState {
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
                let idx = self.active_tab;
                self.save_doc(idx, SaveTarget::WithEncoding(enc), None)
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
}
