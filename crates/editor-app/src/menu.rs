use editor_core::{
    Command, EditorState, EncodingId, LineEnding, PaletteMode, SaveTarget, UiRequest, UiTheme,
};

#[derive(Debug, Clone)]
pub enum MenuAction {
    Command(Command),
    ReopenEncoding(EncodingId),
    SaveEncoding(EncodingId),
    SetLineEnding(LineEnding),
    SetSyntax(String),
    SetTheme(String),
    OpenPalette(PaletteMode),
    // Tab-specific right-click context actions
    TabTogglePin(usize),
    TabClose(usize),
    TabCloseOthers(usize),
    TabCloseToRight(usize),
    TabCopyPath(usize),
    TabCopyName(usize),
    TabOpenFolder(usize),
}

#[derive(Debug, Clone)]
pub enum MenuEntry {
    Separator,
    Action {
        label: String,
        shortcut: Option<String>,
        checked: bool,
        action: MenuAction,
    },
    Submenu {
        label: String,
        items: Vec<MenuEntry>,
    },
}

#[derive(Debug, Clone)]
pub struct TopMenu {
    pub label: &'static str,
    pub items: Vec<MenuEntry>,
}

#[derive(Debug, Default, Clone)]
pub struct MenuState {
    pub open_top: Option<usize>,
    pub open_submenu: Option<usize>,
    /// Right-click tab context menu: `(tab_idx, anchor_x, anchor_y)`
    pub tab_context: Option<(usize, i32, i32)>,
    /// Highlighted row of the open dropdown or tab context menu; follows both mouse and keyboard.
    pub selected: Option<usize>,
    /// Highlighted row of the open submenu; `Some` means the arrow keys act on the submenu.
    pub sub_selected: Option<usize>,
}

/// Keys that act on an open menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Activate,
}

fn is_selectable(entry: &MenuEntry) -> bool {
    !matches!(entry, MenuEntry::Separator)
}

/// The row that Up/Down/Home/End moves to, skipping separators and wrapping around.
fn step(entries: &[MenuEntry], from: Option<usize>, key: MenuKey) -> Option<usize> {
    let first = entries.iter().position(is_selectable);
    let last = entries.iter().rposition(is_selectable);
    match (key, from) {
        (MenuKey::Down, Some(i)) => entries
            .iter()
            .enumerate()
            .skip(i + 1)
            .find(|(_, e)| is_selectable(e))
            .map(|(n, _)| n)
            .or(first),
        (MenuKey::Up, Some(i)) => entries.iter().take(i).rposition(is_selectable).or(last),
        (MenuKey::Up, None) | (MenuKey::End, _) => last,
        _ => first,
    }
}

impl MenuState {
    pub fn is_open(&self) -> bool {
        self.open_top.is_some()
    }

    pub fn has_any_popup(&self) -> bool {
        self.open_top.is_some() || self.tab_context.is_some()
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Open a menu bar dropdown, with row `selected` highlighted.
    pub fn open_menu(&mut self, top: usize, selected: Option<usize>) {
        *self = Self {
            open_top: Some(top),
            selected,
            ..Self::default()
        };
    }

    /// Open the context menu of tab `idx` at `(x, y)`, with row `selected` highlighted.
    pub fn open_tab_context(&mut self, idx: usize, x: i32, y: i32, selected: Option<usize>) {
        *self = Self {
            tab_context: Some((idx, x, y)),
            selected,
            ..Self::default()
        };
    }

    /// Apply a key to the open menu. `menus` is the menu bar and `context` the tab context menu.
    /// Returns the action to run when an entry was chosen; the menu is closed by then.
    pub fn handle_key(
        &mut self,
        key: MenuKey,
        menus: &[TopMenu],
        context: &[MenuEntry],
    ) -> Option<MenuAction> {
        let entries = match self.open_top {
            Some(top) => menus.get(top)?.items.as_slice(),
            None => context,
        };
        let submenu = |row: Option<usize>| match entries.get(row?) {
            Some(MenuEntry::Submenu { items, .. }) => Some(items.as_slice()),
            _ => None,
        };
        // The submenu has the keyboard once one of its rows is highlighted
        let in_submenu = self.sub_selected.and(submenu(self.open_submenu));

        match key {
            MenuKey::Up | MenuKey::Down | MenuKey::Home | MenuKey::End => {
                if let Some(items) = in_submenu {
                    self.sub_selected = step(items, self.sub_selected, key);
                } else {
                    self.selected = step(entries, self.selected, key);
                    self.open_submenu = None;
                }
            }
            MenuKey::Left if in_submenu.is_some() => {
                self.open_submenu = None;
                self.sub_selected = None;
            }
            MenuKey::Left | MenuKey::Right | MenuKey::Activate => {
                if in_submenu.is_none() && key != MenuKey::Left {
                    if let Some(items) = submenu(self.selected) {
                        self.open_submenu = self.selected;
                        self.sub_selected = step(items, None, MenuKey::Home);
                        return None;
                    }
                }
                if key == MenuKey::Activate {
                    let (items, row) = match in_submenu {
                        Some(items) => (items, self.sub_selected),
                        None => (entries, self.selected),
                    };
                    if let Some(MenuEntry::Action { action, .. }) = items.get(row?) {
                        let action = action.clone();
                        self.close();
                        return Some(action);
                    }
                } else if let Some(top) = self.open_top {
                    let delta = if key == MenuKey::Left {
                        menus.len() - 1
                    } else {
                        1
                    };
                    let next = (top + delta) % menus.len();
                    self.open_menu(next, step(&menus[next].items, None, MenuKey::Home));
                }
            }
        }
        None
    }
}

pub fn build_tab_context_menu(state: &EditorState, tab_idx: usize) -> Vec<MenuEntry> {
    let Some(doc) = state.documents.get(tab_idx) else {
        return Vec::new();
    };
    let pin_label = if doc.pinned { "Unpin Tab" } else { "Pin Tab" };
    let close_shortcut = state
        .keymap
        .shortcut_label(Command::CloseTab)
        .map(|s| s.to_string());

    vec![
        MenuEntry::Action {
            label: pin_label.into(),
            shortcut: None,
            checked: doc.pinned,
            action: MenuAction::TabTogglePin(tab_idx),
        },
        MenuEntry::Separator,
        MenuEntry::Action {
            label: "Close".into(),
            shortcut: close_shortcut,
            checked: false,
            action: MenuAction::TabClose(tab_idx),
        },
        MenuEntry::Action {
            label: "Close Others".into(),
            shortcut: None,
            checked: false,
            action: MenuAction::TabCloseOthers(tab_idx),
        },
        MenuEntry::Action {
            label: "Close Tabs to the Right".into(),
            shortcut: None,
            checked: false,
            action: MenuAction::TabCloseToRight(tab_idx),
        },
        MenuEntry::Separator,
        MenuEntry::Action {
            label: "Copy Full File Path".into(),
            shortcut: None,
            checked: false,
            action: MenuAction::TabCopyPath(tab_idx),
        },
        MenuEntry::Action {
            label: "Copy Filename".into(),
            shortcut: None,
            checked: false,
            action: MenuAction::TabCopyName(tab_idx),
        },
        MenuEntry::Action {
            label: "Open Containing Folder".into(),
            shortcut: None,
            checked: false,
            action: MenuAction::TabOpenFolder(tab_idx),
        },
    ]
}

const QUICK_ENCODINGS: &[EncodingId] = &[
    EncodingId::Utf8,
    EncodingId::Utf8Bom,
    EncodingId::Utf16Le,
    EncodingId::Utf16Be,
    EncodingId::Windows1252,
    EncodingId::Windows1250,
    EncodingId::Windows1251,
    EncodingId::Iso8859_1,
    EncodingId::Iso8859_2,
    EncodingId::ShiftJis,
    EncodingId::Gbk,
];

fn cmd_item(state: &EditorState, label: &str, cmd: Command, checked: bool) -> MenuEntry {
    MenuEntry::Action {
        label: label.to_string(),
        shortcut: state.keymap.shortcut_label(cmd).map(|s| s.to_string()),
        checked,
        action: MenuAction::Command(cmd),
    }
}

pub fn build_menus(state: &EditorState) -> Vec<TopMenu> {
    let doc = state.active_doc();
    let cur_enc = doc.encoding;
    let cur_eol = doc.line_ending;
    let cur_syn = &doc.syntax_name;
    let cur_theme = &state.theme.name;

    let mut reopen_enc_items: Vec<MenuEntry> = QUICK_ENCODINGS
        .iter()
        .map(|&enc| MenuEntry::Action {
            label: enc.display_name().to_string(),
            shortcut: None,
            checked: enc == cur_enc,
            action: MenuAction::ReopenEncoding(enc),
        })
        .collect();
    reopen_enc_items.push(MenuEntry::Separator);
    reopen_enc_items.push(MenuEntry::Action {
        label: "All Encodings...".into(),
        shortcut: None,
        checked: false,
        action: MenuAction::OpenPalette(PaletteMode::ReopenEncoding),
    });

    let mut save_enc_items: Vec<MenuEntry> = QUICK_ENCODINGS
        .iter()
        .map(|&enc| MenuEntry::Action {
            label: enc.display_name().to_string(),
            shortcut: None,
            checked: enc == cur_enc,
            action: MenuAction::SaveEncoding(enc),
        })
        .collect();
    save_enc_items.push(MenuEntry::Separator);
    save_enc_items.push(MenuEntry::Action {
        label: "All Encodings...".into(),
        shortcut: None,
        checked: false,
        action: MenuAction::OpenPalette(PaletteMode::SaveEncoding),
    });

    let eol_items = vec![
        MenuEntry::Action {
            label: LineEnding::Lf.long_name().into(),
            shortcut: None,
            checked: cur_eol == LineEnding::Lf,
            action: MenuAction::SetLineEnding(LineEnding::Lf),
        },
        MenuEntry::Action {
            label: LineEnding::Crlf.long_name().into(),
            shortcut: None,
            checked: cur_eol == LineEnding::Crlf,
            action: MenuAction::SetLineEnding(LineEnding::Crlf),
        },
        MenuEntry::Action {
            label: LineEnding::Cr.long_name().into(),
            shortcut: None,
            checked: cur_eol == LineEnding::Cr,
            action: MenuAction::SetLineEnding(LineEnding::Cr),
        },
    ];

    let syntax_items = vec![
        MenuEntry::Action {
            label: "Plain Text (Off)".into(),
            shortcut: None,
            checked: cur_syn == "Plain Text",
            action: MenuAction::SetSyntax("Plain Text".into()),
        },
        MenuEntry::Separator,
        MenuEntry::Action {
            label: "Choose Syntax...".into(),
            shortcut: None,
            checked: false,
            action: MenuAction::OpenPalette(PaletteMode::Syntax),
        },
    ];

    let theme_items: Vec<MenuEntry> = UiTheme::builtin_names()
        .iter()
        .map(|&name| MenuEntry::Action {
            label: name.to_string(),
            shortcut: None,
            checked: cur_theme == name,
            action: MenuAction::SetTheme(name.to_string()),
        })
        .collect();

    vec![
        TopMenu {
            label: "File",
            items: vec![
                cmd_item(state, "New File", Command::NewTab, false),
                cmd_item(state, "Open File...", Command::OpenFile, false),
                cmd_item(
                    state,
                    "Open Recent...",
                    Command::OpenRecentFilesPalette,
                    false,
                ),
                MenuEntry::Separator,
                MenuEntry::Submenu {
                    label: "Reopen with Encoding".into(),
                    items: reopen_enc_items,
                },
                MenuEntry::Submenu {
                    label: "Save with Encoding".into(),
                    items: save_enc_items,
                },
                MenuEntry::Separator,
                cmd_item(state, "Save", Command::Save, false),
                cmd_item(state, "Save As...", Command::SaveAs, false),
                cmd_item(state, "Save All", Command::SaveAll, false),
                cmd_item(state, "Reload from Disk", Command::ReloadFromDisk, false),
                MenuEntry::Separator,
                cmd_item(state, "Close Tab", Command::CloseTab, false),
                cmd_item(state, "Reopen Closed Tab", Command::ReopenClosedTab, false),
                cmd_item(state, "Close All Tabs", Command::CloseAllTabs, false),
                MenuEntry::Separator,
                cmd_item(state, "Quit", Command::Quit, false),
            ],
        },
        TopMenu {
            label: "Edit",
            items: vec![
                cmd_item(state, "Undo", Command::Undo, false),
                cmd_item(state, "Redo", Command::Redo, false),
                MenuEntry::Separator,
                cmd_item(state, "Cut", Command::Cut, false),
                cmd_item(state, "Copy", Command::Copy, false),
                cmd_item(state, "Paste", Command::Paste, false),
                MenuEntry::Separator,
                cmd_item(state, "Duplicate Line", Command::DuplicateLine, false),
                cmd_item(state, "Delete Line", Command::DeleteLine, false),
                cmd_item(state, "Move Line Up", Command::MoveLineUp, false),
                cmd_item(state, "Move Line Down", Command::MoveLineDown, false),
                MenuEntry::Separator,
                cmd_item(state, "Indent", Command::IndentLines, false),
                cmd_item(state, "Unindent", Command::UnindentLines, false),
                cmd_item(
                    state,
                    "Trim Trailing Whitespace",
                    Command::TrimTrailingWhitespace,
                    false,
                ),
                MenuEntry::Separator,
                cmd_item(
                    state,
                    "Overwrite Mode",
                    Command::ToggleOverwrite,
                    state.overwrite_mode,
                ),
            ],
        },
        TopMenu {
            label: "Selection",
            items: vec![
                cmd_item(state, "Select All", Command::SelectAll, false),
                cmd_item(state, "Add Next Occurrence", Command::QuickAddNext, false),
                cmd_item(state, "Skip Next Occurrence", Command::QuickSkipNext, false),
                cmd_item(
                    state,
                    "Select All Occurrences",
                    Command::SelectAllOccurrences,
                    false,
                ),
                MenuEntry::Separator,
                cmd_item(state, "Single Selection", Command::CollapseCursors, false),
            ],
        },
        TopMenu {
            label: "Find",
            items: vec![
                cmd_item(state, "Find...", Command::OpenFind, false),
                cmd_item(state, "Find Next", Command::FindNext, false),
                cmd_item(state, "Find Previous", Command::FindPrev, false),
                cmd_item(
                    state,
                    "Find All (Multi-Cursor)",
                    Command::FindAllToCursors,
                    false,
                ),
                MenuEntry::Separator,
                cmd_item(state, "Replace...", Command::OpenReplace, false),
                cmd_item(state, "Replace Next", Command::ReplaceOne, false),
                cmd_item(state, "Replace All", Command::ReplaceAll, false),
                MenuEntry::Separator,
                cmd_item(
                    state,
                    "Use Selection for Find",
                    Command::UseSelectionForFind,
                    false,
                ),
            ],
        },
        TopMenu {
            label: "View",
            items: vec![
                cmd_item(state, "Word Wrap", Command::ToggleWordWrap, doc.word_wrap),
                cmd_item(
                    state,
                    "Line Numbers",
                    Command::ToggleLineNumbers,
                    state.settings.show_line_numbers,
                ),
                cmd_item(
                    state,
                    "Whitespace Visibility",
                    Command::ToggleWhitespace,
                    state.settings.show_whitespace,
                ),
                MenuEntry::Separator,
                MenuEntry::Submenu {
                    label: "Line Endings".into(),
                    items: eol_items,
                },
                MenuEntry::Submenu {
                    label: "Syntax".into(),
                    items: syntax_items,
                },
                MenuEntry::Submenu {
                    label: "Theme".into(),
                    items: theme_items,
                },
                MenuEntry::Separator,
                cmd_item(state, "Zoom In", Command::ZoomIn, false),
                cmd_item(state, "Zoom Out", Command::ZoomOut, false),
                cmd_item(state, "Reset Zoom", Command::ZoomReset, false),
            ],
        },
        TopMenu {
            label: "Goto",
            items: vec![
                cmd_item(state, "Go to Line...", Command::OpenGoToLine, false),
                MenuEntry::Separator,
                cmd_item(state, "Next Tab", Command::NextTab, false),
                cmd_item(state, "Previous Tab", Command::PrevTab, false),
                cmd_item(state, "Switch to Recent Tab", Command::MruNextTab, false),
            ],
        },
        TopMenu {
            label: "Preferences",
            items: vec![
                cmd_item(
                    state,
                    "Settings (User JSON)",
                    Command::OpenUserSettings,
                    false,
                ),
                cmd_item(
                    state,
                    "Settings (Default Reference)",
                    Command::OpenDefaultSettings,
                    false,
                ),
                cmd_item(
                    state,
                    "Key Bindings (User JSON)",
                    Command::OpenUserKeymap,
                    false,
                ),
                MenuEntry::Separator,
                cmd_item(state, "Reload Configuration", Command::ReloadConfig, false),
                cmd_item(
                    state,
                    "Command Palette...",
                    Command::OpenCommandPalette,
                    false,
                ),
            ],
        },
    ]
}

pub fn execute_menu_action(state: &mut EditorState, action: MenuAction) -> UiRequest {
    match action {
        MenuAction::Command(cmd) => state.execute_command(cmd),
        MenuAction::ReopenEncoding(enc) => {
            state.reopen_active_with_encoding(enc);
            state.find.invalidate();
            UiRequest::None
        }
        MenuAction::SaveEncoding(enc) => {
            let idx = state.active_tab;
            state.save_doc(idx, SaveTarget::WithEncoding(enc), None)
        }
        MenuAction::SetLineEnding(eol) => {
            state.active_doc_mut().set_line_ending(eol);
            state.set_status(format!("Line ending set to {}", eol.long_name()));
            UiRequest::None
        }
        MenuAction::SetSyntax(name) => {
            let theme_syn = state.theme.syntax_theme_name.clone();
            state.active_doc_mut().set_syntax(name.clone(), &theme_syn);
            state.set_status(format!("Syntax: {name}"));
            UiRequest::None
        }
        MenuAction::SetTheme(name) => {
            state.set_theme(&name);
            UiRequest::None
        }
        MenuAction::OpenPalette(mode) => {
            state.open_palette(mode);
            UiRequest::None
        }
        MenuAction::TabTogglePin(idx) => {
            state.toggle_pin_tab(idx);
            UiRequest::None
        }
        MenuAction::TabClose(idx) => {
            state.close_tab_ignoring_pin(idx);
            UiRequest::None
        }
        MenuAction::TabCloseOthers(idx) => {
            state.close_other_tabs(idx);
            UiRequest::None
        }
        MenuAction::TabCloseToRight(idx) => {
            state.close_tabs_to_right(idx);
            UiRequest::None
        }
        MenuAction::TabCopyPath(idx) => state.copy_tab_file_path(idx),
        MenuAction::TabCopyName(idx) => state.copy_tab_file_name(idx),
        MenuAction::TabOpenFolder(idx) => state.open_tab_containing_folder(idx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(cmd: Command) -> MenuEntry {
        MenuEntry::Action {
            label: String::new(),
            shortcut: None,
            checked: false,
            action: MenuAction::Command(cmd),
        }
    }

    fn menus() -> Vec<TopMenu> {
        vec![
            TopMenu {
                label: "A",
                items: vec![
                    action(Command::NewTab),
                    MenuEntry::Separator,
                    MenuEntry::Submenu {
                        label: String::new(),
                        items: vec![action(Command::Undo), action(Command::Redo)],
                    },
                ],
            },
            TopMenu {
                label: "B",
                items: vec![action(Command::Save)],
            },
        ]
    }

    #[test]
    fn arrows_skip_separators_and_wrap() {
        let (menus, mut m) = (menus(), MenuState::default());
        m.open_menu(0, Some(0));
        for (key, row) in [
            (MenuKey::Down, 2),
            (MenuKey::Down, 0),
            (MenuKey::Up, 2),
            (MenuKey::Up, 0),
            (MenuKey::End, 2),
            (MenuKey::Home, 0),
        ] {
            assert!(m.handle_key(key, &menus, &[]).is_none());
            assert_eq!(m.selected, Some(row), "{key:?}");
        }
    }

    #[test]
    fn left_and_right_switch_menus() {
        let (menus, mut m) = (menus(), MenuState::default());
        m.open_menu(0, Some(0));
        m.handle_key(MenuKey::Left, &menus, &[]);
        assert_eq!((m.open_top, m.selected), (Some(1), Some(0)));
        m.handle_key(MenuKey::Right, &menus, &[]);
        assert_eq!((m.open_top, m.selected), (Some(0), Some(0)));
    }

    #[test]
    fn submenu_opens_moves_and_runs() {
        let (menus, mut m) = (menus(), MenuState::default());
        m.open_menu(0, Some(2));
        m.handle_key(MenuKey::Right, &menus, &[]);
        assert_eq!((m.open_submenu, m.sub_selected), (Some(2), Some(0)));
        m.handle_key(MenuKey::Left, &menus, &[]);
        assert_eq!((m.open_submenu, m.sub_selected), (None, None));
        assert_eq!((m.open_top, m.selected), (Some(0), Some(2)));

        assert!(m.handle_key(MenuKey::Activate, &menus, &[]).is_none());
        m.handle_key(MenuKey::Down, &menus, &[]);
        assert!(matches!(
            m.handle_key(MenuKey::Activate, &menus, &[]),
            Some(MenuAction::Command(Command::Redo))
        ));
        assert!(!m.has_any_popup());
    }

    #[test]
    fn context_menu_runs_entry_and_ignores_enter_without_selection() {
        let ctx = [action(Command::Save), action(Command::Undo)];
        let mut m = MenuState::default();
        m.open_tab_context(0, 0, 0, None);
        assert!(m.handle_key(MenuKey::Activate, &[], &ctx).is_none());
        assert!(m.has_any_popup());
        m.handle_key(MenuKey::Right, &[], &ctx);
        m.handle_key(MenuKey::Down, &[], &ctx);
        assert!(matches!(
            m.handle_key(MenuKey::Activate, &[], &ctx),
            Some(MenuAction::Command(Command::Save))
        ));
    }
}
