use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use json_comments::StripComments;
use serde::{Deserialize, Serialize};
use toml_edit::DocumentMut;

use crate::encoding::{EncodingId, LineEnding};

pub const DEFAULT_SETTINGS_TOML: &str = r#"# subnotepad Default Settings
# Copy any key into your User settings.toml to override.
# Saving settings.toml reloads changes immediately.

font_family = "monospace"
font_size = 14.0
line_height = 1.4

# "Auto" follows the light or dark setting of the desktop. Built-in themes:
# "Dark (Mariana)", "Dark (Monokai)", "Dark (Solarized)",
# "Light (Clean)", "Light (Solarized)"
theme = "Dark (Mariana)"

# Syntax highlighting is OFF by default for maximum speed & clean viewing.
# Set to true to auto-highlight files on open, or pick a syntax per-tab via View -> Syntax.
syntax_highlighting = false

# Indentation
tab_size = 4
insert_spaces = true
detect_indentation = true
auto_indent = true

# Display & Editing
word_wrap = false
show_line_numbers = true
show_whitespace = false
highlight_current_line = true
highlight_matching_brackets = true
smart_highlighting = true
scroll_past_end = true

# Saving & Encoding
trim_trailing_white_space_on_save = false
default_encoding = "UTF-8"
fallback_encoding = "Windows-1252"
default_line_ending = "LF"

# Performance & Session
large_file_threshold_mb = 20
hot_exit = true
recent_files_limit = 25
"#;

const STARTER_SETTINGS_TOML: &str = r#"# Override any subnotepad default setting here.
# Open "Preferences: Settings (Default Reference)" via Ctrl+Shift+P to view all options.
"#;

const STARTER_KEYMAP_TOML: &str = r#"# subnotepad User Keybindings
# Example:
# [[bindings]]
# keys = ["ctrl+shift+w"] # a chord has two: ["ctrl+k", "ctrl+w"]
# command = "toggle_word_wrap"
"#;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub theme: String,
    pub syntax_highlighting: bool,
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub detect_indentation: bool,
    pub auto_indent: bool,
    pub word_wrap: bool,
    pub show_line_numbers: bool,
    pub show_whitespace: bool,
    pub highlight_current_line: bool,
    pub highlight_matching_brackets: bool,
    pub smart_highlighting: bool,
    pub scroll_past_end: bool,
    pub trim_trailing_white_space_on_save: bool,
    pub default_encoding: String,
    pub fallback_encoding: String,
    pub default_line_ending: String,
    pub large_file_threshold_mb: u64,
    pub hot_exit: bool,
    pub recent_files_limit: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_family: "monospace".into(),
            font_size: 14.0,
            line_height: 1.4,
            theme: "Dark (Mariana)".into(),
            syntax_highlighting: false,
            tab_size: 4,
            insert_spaces: true,
            detect_indentation: true,
            auto_indent: true,
            word_wrap: false,
            show_line_numbers: true,
            show_whitespace: false,
            highlight_current_line: true,
            highlight_matching_brackets: true,
            smart_highlighting: true,
            scroll_past_end: true,
            trim_trailing_white_space_on_save: false,
            default_encoding: "UTF-8".into(),
            fallback_encoding: "Windows-1252".into(),
            default_line_ending: "LF".into(),
            large_file_threshold_mb: 20,
            hot_exit: true,
            recent_files_limit: 25,
        }
    }
}

impl Settings {
    pub fn default_encoding_id(&self) -> EncodingId {
        EncodingId::from_name(&self.default_encoding).unwrap_or(EncodingId::Utf8)
    }

    pub fn fallback_encoding_id(&self) -> EncodingId {
        EncodingId::from_name(&self.fallback_encoding).unwrap_or(EncodingId::Windows1252)
    }

    pub fn default_line_ending_id(&self) -> LineEnding {
        LineEnding::from_name(&self.default_line_ending).unwrap_or(LineEnding::Lf)
    }

    pub fn parse_toml(raw: &str) -> Result<Self, String> {
        let mut s: Settings = toml_edit::de::from_str(raw).map_err(|e| one_line(&e))?;
        s.font_size = s.font_size.clamp(7.0, 72.0);
        s.line_height = s.line_height.clamp(1.0, 2.5);
        s.tab_size = s.tab_size.clamp(1, 16);
        Ok(s)
    }
}

/// `SUBNOTEPAD_CONFIG_DIR` overrides the platform default (used to isolate tests).
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SUBNOTEPAD_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(proj) = ProjectDirs::from("", "", "subnotepad") {
        proj.config_dir().to_path_buf()
    } else {
        PathBuf::from(".subnotepad")
    }
}

pub fn user_settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}

pub fn user_keymap_path() -> PathBuf {
    config_dir().join("keymap.toml")
}

pub fn session_path() -> PathBuf {
    config_dir().join("session.json")
}

pub fn hot_exit_dir() -> PathBuf {
    config_dir().join("hot_exit")
}

/// Create `dir` for the current user only; it holds the text of unsaved files.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Create or truncate a file only the current user can read.
pub fn create_private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let file = options.mode(0o600).open(path)?;
        // `mode` only applies to new files
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
    #[cfg(not(unix))]
    options.open(path)
}

/// A TOML error for the status bar: without the excerpt of the file, but with the line number.
fn one_line(e: &impl std::fmt::Display) -> String {
    let text = e.to_string();
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let first = lines.next().unwrap_or_default();
    match lines.next_back() {
        Some(last) => format!("{first}: {last}"),
        None => first.to_string(),
    }
}

/// `raw` (TOML) with the top-level `key` set to `value`, leaving everything else, comments
/// included, as it is.
fn set_toml_string(raw: &str, key: &str, value: &str) -> Result<String, String> {
    let mut doc: DocumentMut = raw.parse().map_err(|e| one_line(&e))?;
    let mut new = toml_edit::Value::from(value);
    let only_comments = doc.is_empty();
    match doc.get_mut(key) {
        Some(item) => {
            let old = item
                .as_value()
                .ok_or_else(|| format!("{key} is not a value"))?;
            // The comment behind the value
            *new.decor_mut() = old.decor().clone();
            *item = new.into();
        }
        // Only comments so far: `insert` would put the key above them
        None if only_comments => {
            let gap = if raw.is_empty() || raw.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            return Ok(format!("{raw}{gap}{key} = {new}\n"));
        }
        None => {
            doc.insert(key, new.into());
        }
    }
    Ok(doc.to_string())
}

fn write_config(path: &Path, text: &str) -> Result<(), String> {
    crate::async_io::save_rope_streaming(
        &ropey::Rope::from_str(text),
        path,
        EncodingId::Utf8,
        LineEnding::Lf,
    )
    .map(|_| ())
}

/// The settings.json of an older version (JSON with comments) as TOML. Settings this version
/// doesn't know are kept; comments are not.
fn settings_json_to_toml(raw: &str) -> Result<String, String> {
    let mut map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_reader(StripComments::new(raw.as_bytes())).map_err(|e| e.to_string())?;
    // TOML has no null
    map.retain(|_, v| !v.is_null());
    let values = toml_edit::ser::to_string(&map).map_err(|e| e.to_string())?;
    Settings::parse_toml(&values)?;
    Ok(values)
}

/// The keymap.json of an older version (JSON with comments) as TOML. Invalid entries are kept, to
/// be reported when the result is loaded; comments are not.
fn keymap_json_to_toml(raw: &str) -> Result<String, String> {
    let entries: Vec<serde_json::Value> =
        serde_json::from_reader(StripComments::new(raw.as_bytes())).map_err(|e| e.to_string())?;
    let mut bindings = toml_edit::ArrayOfTables::new();
    for (i, entry) in entries.iter().enumerate() {
        let entry =
            toml_edit::ser::to_document(entry).map_err(|e| format!("entry {}: {e}", i + 1))?;
        bindings.push(entry.as_table().clone());
    }
    let mut doc = DocumentMut::new();
    if !bindings.is_empty() {
        doc.insert("bindings", toml_edit::Item::ArrayOfTables(bindings));
    }
    Ok(doc.to_string())
}

/// Create the TOML file `path` if there is none: from the JSON file that versions up to 0.0.9
/// kept beside it, or with only the `starter` comments.
fn create_config(
    path: &Path,
    starter: &str,
    convert: fn(&str) -> Result<String, String>,
) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    let old = path.with_extension("json");
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let text = match fs::read_to_string(&old) {
        Ok(raw) => convert(&raw).map(|values| {
            format!(
                "{starter}# Converted from {}, which is no longer used but kept as a backup.\n\n{values}",
                name(&old)
            )
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(starter.into()),
        Err(e) => Err(e.to_string()),
    }
    .map_err(|e| format!("{} could not be converted to {}: {e}", name(&old), name(path)))?;
    write_config(path, &text)
}

fn create_settings() -> Result<(), String> {
    create_config(
        &user_settings_path(),
        STARTER_SETTINGS_TOML,
        settings_json_to_toml,
    )
}

/// Remember `theme` in the user's settings.toml.
pub fn save_theme_setting(theme: &str) -> Result<(), String> {
    // Never a new file that would hide a settings.json that is still to be converted
    create_settings()?;
    let raw = fs::read_to_string(user_settings_path()).map_err(|e| e.to_string())?;
    let new = set_toml_string(&raw, "theme", theme).map_err(|e| format!("settings.toml: {e}"))?;
    if new != raw {
        write_config(&user_settings_path(), &new)?;
    }
    Ok(())
}

/// Ensure the config directory and settings.toml exist, then load user settings.
pub fn ensure_and_load_settings() -> (Settings, Option<String>) {
    let dir = config_dir();
    if !dir.exists() {
        let _ = create_private_dir(&dir);
    }

    if let Err(e) = create_settings() {
        return (Settings::default(), Some(e));
    }
    let loaded = fs::read_to_string(user_settings_path())
        .map_err(|e| e.to_string())
        .and_then(|raw| Settings::parse_toml(&raw));
    match loaded {
        Ok(s) => (s, None),
        Err(e) => (
            Settings::default(),
            Some(format!("settings.toml error: {e}")),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    // File & Tabs
    NewTab,
    OpenFile,
    Save,
    SaveAs,
    SaveAll,
    ReloadFromDisk,
    CloseTab,
    CloseOtherTabs,
    CloseTabsToRight,
    CloseAllTabs,
    TogglePinTab,
    ReopenClosedTab,
    CopyFilePath,
    CopyFileName,
    OpenContainingFolder,
    NextTab,
    PrevTab,
    MruNextTab,
    SelectTab1,
    SelectTab2,
    SelectTab3,
    SelectTab4,
    SelectTab5,
    SelectTab6,
    SelectTab7,
    SelectTab8,
    SelectTab9,
    // Editing
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    DuplicateLine,
    DeleteLine,
    MoveLineUp,
    MoveLineDown,
    IndentLines,
    UnindentLines,
    TrimTrailingWhitespace,
    ToggleOverwrite,
    // Multi-Cursor
    QuickAddNext,
    QuickSkipNext,
    SelectAllOccurrences,
    CollapseCursors,
    // Search & Navigation
    OpenFind,
    OpenReplace,
    FindNext,
    FindPrev,
    FindAllToCursors,
    ReplaceOne,
    ReplaceAll,
    UseSelectionForFind,
    OpenGoToLine,
    // Encoding, EOL & Syntax pickers
    OpenReopenEncodingPalette,
    OpenSaveEncodingPalette,
    OpenLineEndingPalette,
    OpenSyntaxPalette,
    OpenThemePalette,
    OpenRecentFilesPalette,
    // View & Settings
    ToggleWordWrap,
    ToggleLineNumbers,
    ToggleWhitespace,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    OpenCommandPalette,
    OpenUserSettings,
    OpenDefaultSettings,
    OpenUserKeymap,
    ReloadConfig,
    Quit,
}

impl Command {
    pub fn label(self) -> &'static str {
        match self {
            Self::NewTab => "File: New Tab",
            Self::OpenFile => "File: Open...",
            Self::Save => "File: Save",
            Self::SaveAs => "File: Save As...",
            Self::SaveAll => "File: Save All",
            Self::ReloadFromDisk => "File: Reload / Revert from Disk",
            Self::CloseTab => "File: Close Tab",
            Self::CloseOtherTabs => "Tab: Close Other Tabs",
            Self::CloseTabsToRight => "Tab: Close Tabs to the Right",
            Self::CloseAllTabs => "File: Close All Tabs",
            Self::TogglePinTab => "Tab: Pin / Unpin Tab",
            Self::ReopenClosedTab => "File: Reopen Closed Tab",
            Self::CopyFilePath => "File: Copy Full File Path",
            Self::CopyFileName => "File: Copy Filename",
            Self::OpenContainingFolder => "File: Open Containing Folder",
            Self::NextTab => "Tab: Next Tab",
            Self::PrevTab => "Tab: Previous Tab",
            Self::MruNextTab => "Tab: Switch to Recent Tab",
            Self::SelectTab1 => "Tab: Select Tab 1",
            Self::SelectTab2 => "Tab: Select Tab 2",
            Self::SelectTab3 => "Tab: Select Tab 3",
            Self::SelectTab4 => "Tab: Select Tab 4",
            Self::SelectTab5 => "Tab: Select Tab 5",
            Self::SelectTab6 => "Tab: Select Tab 6",
            Self::SelectTab7 => "Tab: Select Tab 7",
            Self::SelectTab8 => "Tab: Select Tab 8",
            Self::SelectTab9 => "Tab: Select Tab 9",
            Self::Undo => "Edit: Undo",
            Self::Redo => "Edit: Redo",
            Self::Cut => "Edit: Cut",
            Self::Copy => "Edit: Copy",
            Self::Paste => "Edit: Paste",
            Self::SelectAll => "Selection: Select All",
            Self::DuplicateLine => "Line: Duplicate Line / Selection",
            Self::DeleteLine => "Line: Delete Line",
            Self::MoveLineUp => "Line: Move Line Up",
            Self::MoveLineDown => "Line: Move Line Down",
            Self::IndentLines => "Indentation: Indent",
            Self::UnindentLines => "Indentation: Unindent",
            Self::TrimTrailingWhitespace => "Whitespace: Trim Trailing Whitespace",
            Self::ToggleOverwrite => "Edit: Toggle Overwrite / Insert Mode",
            Self::QuickAddNext => "Selection: Quick Add Next Occurrence",
            Self::QuickSkipNext => "Selection: Quick Skip Next Occurrence",
            Self::SelectAllOccurrences => "Selection: Select All Occurrences",
            Self::CollapseCursors => "Selection: Single Selection",
            Self::OpenFind => "Find: Find...",
            Self::OpenReplace => "Find: Replace...",
            Self::FindNext => "Find: Find Next",
            Self::FindPrev => "Find: Find Previous",
            Self::FindAllToCursors => "Find: Find All (Select as Multi-Cursor)",
            Self::ReplaceOne => "Find: Replace Next",
            Self::ReplaceAll => "Find: Replace All",
            Self::UseSelectionForFind => "Find: Use Selection for Find",
            Self::OpenGoToLine => "Go to Line...",
            Self::OpenReopenEncodingPalette => "File: Reopen with Encoding...",
            Self::OpenSaveEncodingPalette => "File: Save with Encoding...",
            Self::OpenLineEndingPalette => "Line Endings: Convert Line Endings...",
            Self::OpenSyntaxPalette => "Set Syntax...",
            Self::OpenThemePalette => "UI: Select Theme / Color Scheme...",
            Self::OpenRecentFilesPalette => "File: Open Recent...",
            Self::ToggleWordWrap => "View: Toggle Word Wrap",
            Self::ToggleLineNumbers => "View: Toggle Line Numbers",
            Self::ToggleWhitespace => "View: Toggle Whitespace Visibility",
            Self::ZoomIn => "View: Zoom In",
            Self::ZoomOut => "View: Zoom Out",
            Self::ZoomReset => "View: Reset Zoom",
            Self::OpenCommandPalette => "Command Palette",
            Self::OpenUserSettings => "Preferences: Settings (User TOML)",
            Self::OpenDefaultSettings => "Preferences: Settings (Default Reference)",
            Self::OpenUserKeymap => "Preferences: Key Bindings (User TOML)",
            Self::ReloadConfig => "Preferences: Reload Configuration",
            Self::Quit => "File: Quit",
        }
    }

    pub fn palette_commands() -> &'static [Command] {
        &[
            Self::OpenReopenEncodingPalette,
            Self::OpenSaveEncodingPalette,
            Self::OpenLineEndingPalette,
            Self::OpenSyntaxPalette,
            Self::OpenThemePalette,
            Self::OpenRecentFilesPalette,
            Self::NewTab,
            Self::OpenFile,
            Self::Save,
            Self::SaveAs,
            Self::SaveAll,
            Self::ReloadFromDisk,
            Self::CloseTab,
            Self::CloseOtherTabs,
            Self::CloseTabsToRight,
            Self::CloseAllTabs,
            Self::TogglePinTab,
            Self::ReopenClosedTab,
            Self::CopyFilePath,
            Self::CopyFileName,
            Self::OpenContainingFolder,
            Self::OpenFind,
            Self::OpenReplace,
            Self::OpenGoToLine,
            Self::ToggleWordWrap,
            Self::ToggleLineNumbers,
            Self::ToggleWhitespace,
            Self::ToggleOverwrite,
            Self::TrimTrailingWhitespace,
            Self::DuplicateLine,
            Self::DeleteLine,
            Self::MoveLineUp,
            Self::MoveLineDown,
            Self::QuickAddNext,
            Self::SelectAllOccurrences,
            Self::ZoomIn,
            Self::ZoomOut,
            Self::ZoomReset,
            Self::OpenUserSettings,
            Self::OpenDefaultSettings,
            Self::OpenUserKeymap,
            Self::ReloadConfig,
            Self::Quit,
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyStroke {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String, // normalized lowercase: "f", "enter", "up", "tab", "f3", "pageup", etc.
}

impl KeyStroke {
    pub fn parse(spec: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut key = None;
        for part in spec.split('+').map(|s| s.trim().to_ascii_lowercase()) {
            match part.as_str() {
                "ctrl" | "control" | "primary" | "cmd" | "super" => ctrl = true,
                "alt" | "opt" | "option" => alt = true,
                "shift" => shift = true,
                "" => {}
                other => {
                    key = Some(match other {
                        "return" => "enter".to_string(),
                        "esc" => "escape".to_string(),
                        "ins" | "insert" => "insert".to_string(),
                        "plus" => "=".to_string(),
                        "minus" => "-".to_string(),
                        "pgup" => "pageup".to_string(),
                        "pgdn" | "pgdown" => "pagedown".to_string(),
                        k => k.to_string(),
                    });
                }
            }
        }
        Some(Self {
            ctrl,
            alt,
            shift,
            key: key?,
        })
    }

    /// Label shown in menus and the command palette, such as `Ctrl+Alt+S`.
    pub fn display(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        let k = match self.key.as_str() {
            "enter" => "Enter".to_string(),
            "backspace" => "Backspace".to_string(),
            "delete" => "Del".to_string(),
            "escape" => "Esc".to_string(),
            "insert" => "Ins".to_string(),
            "tab" => "Tab".to_string(),
            "pageup" => "PgUp".to_string(),
            "pagedown" => "PgDn".to_string(),
            "up" => "Up".to_string(),
            "down" => "Down".to_string(),
            "left" => "Left".to_string(),
            "right" => "Right".to_string(),
            "home" => "Home".to_string(),
            "end" => "End".to_string(),
            other => other.to_uppercase(),
        };
        parts.push(&k);
        parts.join("+")
    }
}

#[derive(Debug, Deserialize)]
struct KeymapEntry {
    keys: Vec<String>,
    command: Command,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeymapFile {
    /// Not `KeymapEntry` yet, so that one invalid entry doesn't disable the others
    #[serde(default)]
    bindings: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Keymap {
    single: HashMap<KeyStroke, Command>,
    chords: HashMap<(KeyStroke, KeyStroke), Command>,
    display_by_cmd: HashMap<Command, String>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl Keymap {
    pub fn with_defaults() -> Self {
        let mut km = Self {
            single: HashMap::new(),
            chords: HashMap::new(),
            display_by_cmd: HashMap::new(),
        };

        let defaults: &[(&[&str], Command)] = &[
            (&["ctrl+t"], Command::NewTab),
            (&["ctrl+n"], Command::NewTab),
            (&["ctrl+o"], Command::OpenFile),
            (&["ctrl+s"], Command::Save),
            (&["ctrl+shift+s"], Command::SaveAs),
            (&["ctrl+alt+s"], Command::SaveAll),
            (&["f5"], Command::ReloadFromDisk),
            (&["ctrl+w"], Command::CloseTab),
            (&["ctrl+shift+t"], Command::ReopenClosedTab),
            (&["ctrl+pagedown"], Command::NextTab),
            (&["ctrl+pageup"], Command::PrevTab),
            (&["ctrl+tab"], Command::MruNextTab),
            (&["ctrl+1"], Command::SelectTab1),
            (&["ctrl+2"], Command::SelectTab2),
            (&["ctrl+3"], Command::SelectTab3),
            (&["ctrl+4"], Command::SelectTab4),
            (&["ctrl+5"], Command::SelectTab5),
            (&["ctrl+6"], Command::SelectTab6),
            (&["ctrl+7"], Command::SelectTab7),
            (&["ctrl+8"], Command::SelectTab8),
            (&["ctrl+9"], Command::SelectTab9),
            (&["ctrl+z"], Command::Undo),
            (&["ctrl+y"], Command::Redo),
            (&["ctrl+shift+z"], Command::Redo),
            (&["ctrl+x"], Command::Cut),
            (&["ctrl+c"], Command::Copy),
            (&["ctrl+v"], Command::Paste),
            (&["ctrl+a"], Command::SelectAll),
            (&["ctrl+shift+d"], Command::DuplicateLine),
            (&["ctrl+shift+k"], Command::DeleteLine),
            (&["ctrl+shift+up"], Command::MoveLineUp),
            (&["ctrl+shift+down"], Command::MoveLineDown),
            (&["ctrl+]"], Command::IndentLines),
            (&["ctrl+["], Command::UnindentLines),
            (&["insert"], Command::ToggleOverwrite),
            (&["ctrl+d"], Command::QuickAddNext),
            (&["ctrl+k", "ctrl+d"], Command::QuickSkipNext),
            (&["alt+f3"], Command::SelectAllOccurrences),
            (&["ctrl+f"], Command::OpenFind),
            (&["ctrl+h"], Command::OpenReplace),
            (&["f3"], Command::FindNext),
            (&["shift+f3"], Command::FindPrev),
            (&["ctrl+alt+enter"], Command::ReplaceAll),
            (&["ctrl+shift+h"], Command::ReplaceOne),
            (&["ctrl+e"], Command::UseSelectionForFind),
            (&["ctrl+g"], Command::OpenGoToLine),
            (&["ctrl+shift+p"], Command::OpenCommandPalette),
            (&["ctrl+="], Command::ZoomIn),
            (&["ctrl+-"], Command::ZoomOut),
            (&["ctrl+0"], Command::ZoomReset),
            (&["alt+z"], Command::ToggleWordWrap),
            (&["escape"], Command::Quit),
            (&["ctrl+q"], Command::Quit),
        ];

        for &(keys, cmd) in defaults {
            km.bind(keys, cmd);
        }
        km
    }

    /// Bind one key or a two-key chord. `false` when `keys` isn't a valid shortcut.
    pub fn bind(&mut self, keys: &[&str], cmd: Command) -> bool {
        if keys.len() == 1 {
            if let Some(ks) = KeyStroke::parse(keys[0]) {
                self.display_by_cmd
                    .entry(cmd)
                    .or_insert_with(|| ks.display());
                self.single.insert(ks, cmd);
                return true;
            }
        } else if keys.len() == 2 {
            if let (Some(k1), Some(k2)) = (KeyStroke::parse(keys[0]), KeyStroke::parse(keys[1])) {
                let disp = format!("{}, {}", k1.display(), k2.display());
                self.display_by_cmd.entry(cmd).or_insert(disp);
                self.chords.insert((k1, k2), cmd);
                return true;
            }
        }
        false
    }

    /// The defaults plus the user's keymap.toml, which is created if there is none. Invalid entries
    /// are skipped and reported.
    pub fn load_with_user_overrides() -> (Self, Option<String>) {
        let mut km = Self::with_defaults();
        let path = user_keymap_path();
        if let Err(e) = create_config(&path, STARTER_KEYMAP_TOML, keymap_json_to_toml) {
            return (km, Some(e));
        }
        let loaded = fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| toml_edit::de::from_str::<KeymapFile>(&raw).map_err(|e| one_line(&e)));
        let entries = match loaded {
            Ok(file) => file.bindings,
            Err(e) => return (km, Some(format!("keymap.toml error: {e}"))),
        };
        let mut problems = Vec::new();
        for (i, entry) in entries.into_iter().enumerate() {
            let problem = match serde_json::from_value::<KeymapEntry>(entry) {
                Ok(e) => {
                    let refs: Vec<&str> = e.keys.iter().map(|s| s.as_str()).collect();
                    if km.bind(&refs, e.command) {
                        continue;
                    }
                    format!("invalid keys {:?}", e.keys)
                }
                Err(e) => {
                    // Without serde's list of every valid command
                    let e = e.to_string();
                    e.split(", expected").next().unwrap_or(&e).to_string()
                }
            };
            problems.push(format!("entry {}: {problem}", i + 1));
        }
        let problem =
            (!problems.is_empty()).then(|| format!("keymap.toml: skipped {}", problems.join("; ")));
        (km, problem)
    }

    pub fn lookup_single(&self, ks: &KeyStroke) -> Option<Command> {
        self.single.get(ks).copied()
    }

    pub fn is_chord_prefix(&self, ks: &KeyStroke) -> bool {
        self.chords.keys().any(|(first, _)| first == ks)
    }

    pub fn lookup_chord(&self, first: &KeyStroke, second: &KeyStroke) -> Option<Command> {
        self.chords.get(&(first.clone(), second.clone())).copied()
    }

    pub fn shortcut_label(&self, cmd: Command) -> Option<&str> {
        self.display_by_cmd.get(&cmd).map(|s| s.as_str())
    }
}

/// Sublime-style fuzzy matcher returning `(score, matched_char_indices)`.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<(i32, Vec<usize>)> {
    let q_chars: Vec<char> = query.chars().flat_map(|c| c.to_lowercase()).collect();
    if q_chars.is_empty() {
        return Some((0, Vec::new()));
    }
    let c_chars: Vec<char> = candidate.chars().collect();
    // Lowercasing can turn one char into several (`İ`), so keep the original position with each
    let c_lower = c_chars
        .iter()
        .enumerate()
        .flat_map(|(ci, c)| c.to_lowercase().map(move |l| (ci, l)));

    let mut indices = Vec::with_capacity(q_chars.len());
    let mut qi = 0usize;
    let mut score = 0i32;
    let mut last_match: Option<usize> = None;

    for (ci, ch) in c_lower {
        if qi < q_chars.len() && ch == q_chars[qi] {
            if last_match == Some(ci) {
                qi += 1; // the rest of the same char
                continue;
            }
            indices.push(ci);
            score += 10;
            if ci == 0 {
                score += 20;
            } else {
                let prev = c_chars[ci - 1];
                if prev == ' ' || prev == ':' || prev == '_' || prev == '-' || prev == '/' {
                    score += 15;
                } else if c_chars[ci].is_uppercase() && prev.is_lowercase() {
                    score += 12;
                }
            }
            if let Some(prev_idx) = last_match {
                if ci == prev_idx + 1 {
                    score += 15;
                } else {
                    score -= (ci - prev_idx) as i32;
                }
            }
            last_match = Some(ci);
            qi += 1;
        }
    }

    if qi == q_chars.len() {
        // Mildly prefer shorter candidates on ties
        score -= (c_chars.len() as i32) / 4;
        Some((score, indices))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_a_string_keeps_comments_and_other_keys() {
        let set = |raw: &str| set_toml_string(raw, "theme", "New \"x\"");
        for (raw, want) in [
            ("", "theme = 'New \"x\"'\n"),
            ("# only", "# only\ntheme = 'New \"x\"'\n"),
            (
                "# top\ntheme = \"Old\" # behind\nb = 1\n",
                "# top\ntheme = 'New \"x\"' # behind\nb = 1\n",
            ),
            (
                "b = 1\n\n[other]\ntheme = \"inner\"\n",
                "b = 1\ntheme = 'New \"x\"'\n\n[other]\ntheme = \"inner\"\n",
            ),
        ] {
            assert_eq!(set(raw).unwrap(), want);
        }
        assert!(set("broken").is_err());
        assert!(set("[theme]\na = 1\n").is_err());
    }

    #[test]
    fn default_settings_text_lists_every_setting_with_its_default() {
        let s = Settings::parse_toml(DEFAULT_SETTINGS_TOML).unwrap();
        assert_eq!(s, Settings::default());
        let keys = |doc: &DocumentMut| {
            let mut keys: Vec<String> = doc.iter().map(|(k, _)| k.to_string()).collect();
            keys.sort();
            keys
        };
        assert_eq!(
            keys(&DEFAULT_SETTINGS_TOML.parse().unwrap()),
            keys(&toml_edit::ser::to_document(&s).unwrap())
        );
    }

    #[test]
    fn old_json_settings_become_toml() {
        let raw = r#"{
            // my font
            "font_family": "A \"b\" \\ ż",
            "font_size": 18, /* whole number */
            "line_height": 1.5,
            "word_wrap": true,
            "nothing": null,
            "from_the_future": {"a": [1, "x"]}
        }"#;
        let toml = settings_json_to_toml(raw).unwrap();
        let want = Settings {
            font_family: "A \"b\" \\ ż".into(),
            font_size: 18.0,
            line_height: 1.5,
            word_wrap: true,
            ..Settings::default()
        };
        assert_eq!(Settings::parse_toml(&toml).unwrap(), want);
        assert!(toml.contains("from_the_future"), "{toml}");

        assert!(settings_json_to_toml("{ broken").is_err());
        assert!(settings_json_to_toml("{ \"tab_size\": \"x\" }").is_err());
    }

    #[test]
    fn toml_errors_fit_in_the_status_bar() {
        let e = Settings::parse_toml("tab_size = 4\nword_wrap = 5\n").unwrap_err();
        assert!(!e.contains('\n') && e.contains("line 2"), "{e}");
    }

    #[test]
    fn test_fuzzy_match() {
        let m1 = fuzzy_match("rwe", "File: Reopen with Encoding...").unwrap();
        let m2 = fuzzy_match("swe", "File: Save with Encoding...").unwrap();
        assert!(m1.0 > 0);
        assert!(m2.0 > 0);
        assert!(fuzzy_match("zzz", "File: Save").is_none());
        // `İ` becomes two chars in lowercase; positions still count the original ones
        assert_eq!(fuzzy_match("l", "İstanbul").unwrap().1, [7]);
        assert_eq!(fuzzy_match("İs", "İstanbul").unwrap().1, [0, 1]);
    }

    #[test]
    fn test_default_keymap_ctrl_t_and_esc() {
        let km = Keymap::with_defaults();
        assert_eq!(
            km.lookup_single(&KeyStroke::parse("ctrl+t").unwrap()),
            Some(Command::NewTab)
        );
        assert_eq!(
            km.lookup_single(&KeyStroke::parse("escape").unwrap()),
            Some(Command::Quit)
        );
        assert_eq!(
            km.lookup_single(&KeyStroke::parse("ins").unwrap()),
            Some(Command::ToggleOverwrite)
        );
        assert_eq!(
            km.lookup_single(&KeyStroke::parse("insert").unwrap()),
            Some(Command::ToggleOverwrite)
        );
        assert_eq!(km.shortcut_label(Command::ToggleOverwrite), Some("Ins"));
    }

    #[test]
    fn test_shortcut_label_of_a_default_key() {
        let km = Keymap::with_defaults();
        assert_eq!(km.shortcut_label(Command::Save), Some("Ctrl+S"));
        // Both "ctrl" and "cmd" spellings parse to the same shortcut
        assert_eq!(
            KeyStroke::parse("ctrl+s"),
            Some(KeyStroke {
                ctrl: true,
                alt: false,
                shift: false,
                key: "s".into(),
            })
        );
        assert_eq!(KeyStroke::parse("cmd+s"), KeyStroke::parse("ctrl+s"));
    }

    #[test]
    fn test_shortcut_labels() {
        let label = |spec: &str| KeyStroke::parse(spec).unwrap().display();
        assert_eq!(label("ctrl+alt+s"), "Ctrl+Alt+S");
        assert_eq!(label("ctrl+alt+enter"), "Ctrl+Alt+Enter");
        assert_eq!(label("alt+f3"), "Alt+F3");
        assert_eq!(label("ctrl+shift+up"), "Ctrl+Shift+Up");
        assert_eq!(label("ctrl+tab"), "Ctrl+Tab");
        assert_eq!(label("ctrl+backspace"), "Ctrl+Backspace");
    }
}
