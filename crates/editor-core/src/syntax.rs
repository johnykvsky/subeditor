use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[allow(clippy::self_named_constructors)]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn to_u32_rgb(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }
}

/// Token color palette for the built-in lightweight syntax highlighter.
#[derive(Debug, Clone, Copy)]
pub struct SyntaxPalette {
    pub comment: Rgba,
    pub section: Rgba,
    pub key: Rgba,
    pub string: Rgba,
    pub string_quote: Rgba,
    pub escape: Rgba,
    pub number: Rgba,
    pub boolean: Rgba,
    pub keyword: Rgba,
    pub func: Rgba,
    pub type_name: Rgba,
    pub operator: Rgba,
    pub punctuation: Rgba,
}

impl SyntaxPalette {
    /// Authentic Sublime Text 4 Mariana syntax colors (matches `sub-syn.jpg`).
    pub const fn mariana() -> Self {
        Self {
            comment: Rgba::rgb(0x7E, 0x88, 0x96),
            section: Rgba::rgb(0xEC, 0xEF, 0xF4),
            key: Rgba::rgb(0x5F, 0xB3, 0xB3),
            string: Rgba::rgb(0x99, 0xC7, 0x94),
            string_quote: Rgba::rgb(0x5F, 0xB3, 0xB3),
            escape: Rgba::rgb(0xFA, 0xC8, 0x63),
            number: Rgba::rgb(0xF9, 0x91, 0x57),
            boolean: Rgba::rgb(0xEC, 0x5F, 0x67),
            keyword: Rgba::rgb(0xC5, 0x94, 0xC5),
            func: Rgba::rgb(0x66, 0x99, 0xCC),
            type_name: Rgba::rgb(0xFA, 0xC8, 0x63),
            operator: Rgba::rgb(0xF9, 0x7B, 0x58),
            punctuation: Rgba::rgb(0xD8, 0xDE, 0xE9),
        }
    }

    /// Authentic Sublime Text Monokai syntax colors.
    pub const fn monokai() -> Self {
        Self {
            comment: Rgba::rgb(0x75, 0x71, 0x5E),
            section: Rgba::rgb(0xF8, 0xF8, 0xF2),
            key: Rgba::rgb(0x66, 0xD9, 0xEF),
            string: Rgba::rgb(0xE6, 0xDB, 0x74),
            string_quote: Rgba::rgb(0xE6, 0xDB, 0x74),
            escape: Rgba::rgb(0xAE, 0x81, 0xFF),
            number: Rgba::rgb(0xAE, 0x81, 0xFF),
            boolean: Rgba::rgb(0xAE, 0x81, 0xFF),
            keyword: Rgba::rgb(0xF9, 0x26, 0x72),
            func: Rgba::rgb(0xA6, 0xE2, 0x2E),
            type_name: Rgba::rgb(0x66, 0xD9, 0xEF),
            operator: Rgba::rgb(0xF9, 0x26, 0x72),
            punctuation: Rgba::rgb(0xF8, 0xF8, 0xF2),
        }
    }

    pub const fn solarized_dark() -> Self {
        Self {
            comment: Rgba::rgb(0x58, 0x6E, 0x75),
            section: Rgba::rgb(0x93, 0xA1, 0xA1),
            key: Rgba::rgb(0x26, 0x8B, 0xD2),
            string: Rgba::rgb(0x2A, 0xA1, 0x98),
            string_quote: Rgba::rgb(0x2A, 0xA1, 0x98),
            escape: Rgba::rgb(0xCB, 0x4B, 0x16),
            number: Rgba::rgb(0xD3, 0x36, 0x82),
            boolean: Rgba::rgb(0xCB, 0x4B, 0x16),
            keyword: Rgba::rgb(0x85, 0x99, 0x00),
            func: Rgba::rgb(0x26, 0x8B, 0xD2),
            type_name: Rgba::rgb(0xB5, 0x89, 0x00),
            operator: Rgba::rgb(0x85, 0x99, 0x00),
            punctuation: Rgba::rgb(0x83, 0x94, 0x96),
        }
    }

    pub const fn light_clean() -> Self {
        Self {
            comment: Rgba::rgb(0x6E, 0x77, 0x81),
            section: Rgba::rgb(0x1F, 0x23, 0x28),
            key: Rgba::rgb(0x05, 0x50, 0xAE),
            string: Rgba::rgb(0x11, 0x63, 0x29),
            string_quote: Rgba::rgb(0x11, 0x63, 0x29),
            escape: Rgba::rgb(0x95, 0x38, 0x00),
            number: Rgba::rgb(0x95, 0x38, 0x00),
            boolean: Rgba::rgb(0xCF, 0x22, 0x2E),
            keyword: Rgba::rgb(0x82, 0x50, 0xDF),
            func: Rgba::rgb(0x09, 0x69, 0xDA),
            type_name: Rgba::rgb(0x95, 0x38, 0x00),
            operator: Rgba::rgb(0xCF, 0x22, 0x2E),
            punctuation: Rgba::rgb(0x24, 0x29, 0x2F),
        }
    }

    pub const fn solarized_light() -> Self {
        Self {
            comment: Rgba::rgb(0x93, 0xA1, 0xA1),
            section: Rgba::rgb(0x58, 0x6E, 0x75),
            key: Rgba::rgb(0x26, 0x8B, 0xD2),
            string: Rgba::rgb(0x2A, 0xA1, 0x98),
            string_quote: Rgba::rgb(0x2A, 0xA1, 0x98),
            escape: Rgba::rgb(0xCB, 0x4B, 0x16),
            number: Rgba::rgb(0xD3, 0x36, 0x82),
            boolean: Rgba::rgb(0xCB, 0x4B, 0x16),
            keyword: Rgba::rgb(0x85, 0x99, 0x00),
            func: Rgba::rgb(0x26, 0x8B, 0xD2),
            type_name: Rgba::rgb(0xB5, 0x89, 0x00),
            operator: Rgba::rgb(0x85, 0x99, 0x00),
            punctuation: Rgba::rgb(0x65, 0x7B, 0x83),
        }
    }

    pub fn by_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "light" | "light (clean)" | "github" | "inspiredgithub" => Self::light_clean(),
            "monokai" | "dark (monokai)" | "base16-mocha.dark" => Self::monokai(),
            "solarized-dark" | "dark (solarized)" | "solarized (dark)" => Self::solarized_dark(),
            "solarized-light" | "light (solarized)" | "solarized (light)" => {
                Self::solarized_light()
            }
            _ => Self::mariana(),
        }
    }
}

/// Complete visual palette for both editor text and authentic Sublime Text chrome.
#[derive(Debug, Clone)]
pub struct UiTheme {
    pub name: String,
    pub is_dark: bool,
    pub editor_bg: Rgba,
    pub editor_fg: Rgba,
    pub gutter_bg: Rgba,
    pub gutter_fg: Rgba,
    pub gutter_active_fg: Rgba,
    pub current_line_bg: Rgba,
    pub selection_bg: Rgba,
    pub caret: Rgba,
    pub find_match_bg: Rgba,
    pub find_active_bg: Rgba,
    pub smart_highlight_bg: Rgba,
    pub bracket_match_bg: Rgba,
    pub whitespace_fg: Rgba,
    pub scrollbar_track: Rgba,
    pub scrollbar_thumb: Rgba,
    pub menu_bar_bg: Rgba,
    pub menu_bg: Rgba,
    pub menu_hover_bg: Rgba,
    pub menu_separator: Rgba,
    pub menu_fg: Rgba,
    pub menu_muted_fg: Rgba,
    pub tab_bar_bg: Rgba,
    pub tab_active_bg: Rgba,
    pub tab_inactive_bg: Rgba,
    pub tab_hover_bg: Rgba,
    pub tab_accent: Rgba,
    pub tab_fg: Rgba,
    pub tab_inactive_fg: Rgba,
    pub tab_dirty_dot: Rgba,
    pub panel_bg: Rgba,
    pub panel_border: Rgba,
    pub input_bg: Rgba,
    pub input_focus_border: Rgba,
    pub button_bg: Rgba,
    pub button_active_bg: Rgba,
    pub button_fg: Rgba,
    pub status_bar_bg: Rgba,
    pub status_bar_fg: Rgba,
    pub status_bar_accent: Rgba,
    pub palette_bg: Rgba,
    pub palette_selected_bg: Rgba,
    pub palette_match_fg: Rgba,
    pub syntax_theme_name: String,
    pub syntax: SyntaxPalette,
}

/// Value of the `theme` setting that follows the light or dark setting of the desktop.
pub const AUTO_THEME: &str = "Auto";

impl UiTheme {
    /// Authentic Sublime Text 4 Mariana + Adaptive Dark color scheme.
    pub fn dark_mariana() -> Self {
        Self {
            name: "Dark (Mariana)".into(),
            is_dark: true,
            editor_bg: Rgba::rgb(0x30, 0x38, 0x41),
            editor_fg: Rgba::rgb(0xD8, 0xDE, 0xE9),
            gutter_bg: Rgba::rgb(0x30, 0x38, 0x41),
            gutter_fg: Rgba::rgb(0x6C, 0x79, 0x86),
            gutter_active_fg: Rgba::rgb(0xD8, 0xDE, 0xE9),
            current_line_bg: Rgba::rgb(0x38, 0x42, 0x4D),
            selection_bg: Rgba::rgba(0x4E, 0x5A, 0x65, 0xE0),
            caret: Rgba::rgb(0xFF, 0xCC, 0x66),
            find_match_bg: Rgba::rgba(0xF9, 0xAE, 0x58, 0x55),
            find_active_bg: Rgba::rgba(0xF9, 0xAE, 0x58, 0xBD),
            smart_highlight_bg: Rgba::rgba(0x5F, 0xB3, 0xB3, 0x44),
            bracket_match_bg: Rgba::rgba(0x5F, 0xB3, 0xB3, 0x60),
            whitespace_fg: Rgba::rgb(0x54, 0x60, 0x6D),
            scrollbar_track: Rgba::rgb(0x2B, 0x32, 0x3B),
            scrollbar_thumb: Rgba::rgb(0x52, 0x5E, 0x6B),
            menu_bar_bg: Rgba::rgb(0x23, 0x29, 0x30),
            menu_bg: Rgba::rgb(0x28, 0x2F, 0x38),
            menu_hover_bg: Rgba::rgb(0x3B, 0x4A, 0x5A),
            menu_separator: Rgba::rgb(0x3D, 0x47, 0x53),
            menu_fg: Rgba::rgb(0xD8, 0xDE, 0xE9),
            menu_muted_fg: Rgba::rgb(0x88, 0x94, 0xA2),
            tab_bar_bg: Rgba::rgb(0x22, 0x28, 0x2F),
            tab_active_bg: Rgba::rgb(0x30, 0x38, 0x41),
            tab_inactive_bg: Rgba::rgb(0x26, 0x2D, 0x35),
            tab_hover_bg: Rgba::rgb(0x2C, 0x34, 0x3D),
            tab_accent: Rgba::rgb(0x66, 0x99, 0xCC),
            tab_fg: Rgba::rgb(0xEC, 0xEF, 0xF4),
            tab_inactive_fg: Rgba::rgb(0x95, 0xA0, 0xAD),
            tab_dirty_dot: Rgba::rgb(0xF9, 0xAE, 0x58),
            panel_bg: Rgba::rgb(0x26, 0x2D, 0x35),
            panel_border: Rgba::rgb(0x3E, 0x48, 0x54),
            input_bg: Rgba::rgb(0x1E, 0x24, 0x2B),
            input_focus_border: Rgba::rgb(0x66, 0x99, 0xCC),
            button_bg: Rgba::rgb(0x34, 0x3E, 0x4A),
            button_active_bg: Rgba::rgb(0x4A, 0x6E, 0x94),
            button_fg: Rgba::rgb(0xE0, 0xE6, 0xEE),
            status_bar_bg: Rgba::rgb(0x22, 0x28, 0x2F),
            status_bar_fg: Rgba::rgb(0xA6, 0xB0, 0xBC),
            status_bar_accent: Rgba::rgb(0x66, 0x99, 0xCC),
            palette_bg: Rgba::rgb(0x28, 0x2F, 0x38),
            palette_selected_bg: Rgba::rgb(0x3B, 0x4A, 0x5A),
            palette_match_fg: Rgba::rgb(0xFF, 0xCC, 0x66),
            syntax_theme_name: "Dark (Mariana)".into(),
            syntax: SyntaxPalette::mariana(),
        }
    }

    /// Authentic Sublime Text Monokai color scheme.
    pub fn dark_monokai() -> Self {
        let mut t = Self::dark_mariana();
        t.name = "Dark (Monokai)".into();
        t.editor_bg = Rgba::rgb(0x27, 0x28, 0x22);
        t.editor_fg = Rgba::rgb(0xF8, 0xF8, 0xF2);
        t.gutter_bg = Rgba::rgb(0x27, 0x28, 0x22);
        t.gutter_fg = Rgba::rgb(0x75, 0x71, 0x5E);
        t.gutter_active_fg = Rgba::rgb(0xF8, 0xF8, 0xF2);
        t.current_line_bg = Rgba::rgb(0x3E, 0x3D, 0x32);
        t.selection_bg = Rgba::rgba(0x49, 0x48, 0x3E, 0xE0);
        t.caret = Rgba::rgb(0xF8, 0xF8, 0xF0);
        t.menu_bar_bg = Rgba::rgb(0x1B, 0x1C, 0x17);
        t.menu_bg = Rgba::rgb(0x22, 0x23, 0x1E);
        t.menu_hover_bg = Rgba::rgb(0x3E, 0x3D, 0x32);
        t.menu_separator = Rgba::rgb(0x3B, 0x3A, 0x32);
        t.tab_bar_bg = Rgba::rgb(0x1A, 0x1B, 0x17);
        t.tab_active_bg = Rgba::rgb(0x27, 0x28, 0x22);
        t.tab_inactive_bg = Rgba::rgb(0x20, 0x21, 0x1C);
        t.tab_hover_bg = Rgba::rgb(0x2E, 0x2F, 0x28);
        t.tab_accent = Rgba::rgb(0xA6, 0xE2, 0x2E);
        t.panel_bg = Rgba::rgb(0x1F, 0x20, 0x1B);
        t.panel_border = Rgba::rgb(0x3B, 0x3A, 0x32);
        t.input_bg = Rgba::rgb(0x17, 0x18, 0x14);
        t.status_bar_bg = Rgba::rgb(0x1A, 0x1B, 0x17);
        t.palette_bg = Rgba::rgb(0x22, 0x23, 0x1E);
        t.palette_selected_bg = Rgba::rgb(0x3E, 0x3D, 0x32);
        t.syntax_theme_name = "Dark (Monokai)".into();
        t.syntax = SyntaxPalette::monokai();
        t
    }

    pub fn light_clean() -> Self {
        Self {
            name: "Light (Clean)".into(),
            is_dark: false,
            editor_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            editor_fg: Rgba::rgb(0x24, 0x29, 0x2F),
            gutter_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            gutter_fg: Rgba::rgb(0x90, 0x99, 0xA4),
            gutter_active_fg: Rgba::rgb(0x24, 0x29, 0x2F),
            current_line_bg: Rgba::rgb(0xF3, 0xF6, 0xFA),
            selection_bg: Rgba::rgba(0xB3, 0xD7, 0xFF, 0xC8),
            caret: Rgba::rgb(0x09, 0x69, 0xDA),
            find_match_bg: Rgba::rgba(0xFF, 0xDF, 0x5D, 0x70),
            find_active_bg: Rgba::rgba(0xF9, 0xA8, 0x25, 0xB8),
            smart_highlight_bg: Rgba::rgba(0x09, 0x69, 0xDA, 0x30),
            bracket_match_bg: Rgba::rgba(0x2D, 0xA4, 0x4E, 0x45),
            whitespace_fg: Rgba::rgb(0xC5, 0xCC, 0xD4),
            scrollbar_track: Rgba::rgb(0xF2, 0xF4, 0xF7),
            scrollbar_thumb: Rgba::rgb(0xC4, 0xCB, 0xD4),
            menu_bar_bg: Rgba::rgb(0xEA, 0xEE, 0xF2),
            menu_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            menu_hover_bg: Rgba::rgb(0xDD, 0xEB, 0xFF),
            menu_separator: Rgba::rgb(0xD8, 0xDE, 0xE4),
            menu_fg: Rgba::rgb(0x1F, 0x23, 0x28),
            menu_muted_fg: Rgba::rgb(0x6E, 0x77, 0x81),
            tab_bar_bg: Rgba::rgb(0xE6, 0xEA, 0xEF),
            tab_active_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            tab_inactive_bg: Rgba::rgb(0xE2, 0xE6, 0xEB),
            tab_hover_bg: Rgba::rgb(0xEE, 0xF1, 0xF5),
            tab_accent: Rgba::rgb(0x09, 0x69, 0xDA),
            tab_fg: Rgba::rgb(0x1F, 0x23, 0x28),
            tab_inactive_fg: Rgba::rgb(0x57, 0x60, 0x6A),
            tab_dirty_dot: Rgba::rgb(0xBF, 0x87, 0x00),
            panel_bg: Rgba::rgb(0xF0, 0xF3, 0xF6),
            panel_border: Rgba::rgb(0xD0, 0xD7, 0xDE),
            input_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            input_focus_border: Rgba::rgb(0x09, 0x69, 0xDA),
            button_bg: Rgba::rgb(0xE2, 0xE7, 0xEC),
            button_active_bg: Rgba::rgb(0x09, 0x69, 0xDA),
            button_fg: Rgba::rgb(0x1F, 0x23, 0x28),
            status_bar_bg: Rgba::rgb(0xE6, 0xEA, 0xEF),
            status_bar_fg: Rgba::rgb(0x42, 0x4A, 0x53),
            status_bar_accent: Rgba::rgb(0x09, 0x69, 0xDA),
            palette_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
            palette_selected_bg: Rgba::rgb(0xDD, 0xEB, 0xFF),
            palette_match_fg: Rgba::rgb(0x09, 0x69, 0xDA),
            syntax_theme_name: "Light (Clean)".into(),
            syntax: SyntaxPalette::light_clean(),
        }
    }

    pub fn solarized_light() -> Self {
        let mut t = Self::light_clean();
        t.name = "Light (Solarized)".into();
        t.editor_bg = Rgba::rgb(0xFD, 0xF6, 0xE3);
        t.gutter_bg = Rgba::rgb(0xFD, 0xF6, 0xE3);
        t.current_line_bg = Rgba::rgb(0xEE, 0xE8, 0xD5);
        t.menu_bar_bg = Rgba::rgb(0xE5, 0xDE, 0xCA);
        t.menu_bg = Rgba::rgb(0xFD, 0xF6, 0xE3);
        t.menu_hover_bg = Rgba::rgb(0xEE, 0xE8, 0xD5);
        t.tab_bar_bg = Rgba::rgb(0xE5, 0xDE, 0xCA);
        t.tab_active_bg = Rgba::rgb(0xFD, 0xF6, 0xE3);
        t.panel_bg = Rgba::rgb(0xEE, 0xE8, 0xD5);
        t.status_bar_bg = Rgba::rgb(0xE5, 0xDE, 0xCA);
        t.syntax_theme_name = "Light (Solarized)".into();
        t.syntax = SyntaxPalette::solarized_light();
        t
    }

    /// The theme for the `theme` setting. `system_dark` is what the desktop uses, if known.
    pub fn for_setting(setting: &str, system_dark: Option<bool>) -> Self {
        match (Self::is_auto(setting), system_dark) {
            (true, Some(false)) => Self::light_clean(),
            (true, _) => Self::dark_mariana(),
            (false, _) => Self::by_name(setting),
        }
    }

    pub fn is_auto(setting: &str) -> bool {
        setting.trim().eq_ignore_ascii_case(AUTO_THEME)
    }

    pub fn solarized_dark() -> Self {
        let mut t = Self::dark_mariana();
        t.name = "Dark (Solarized)".into();
        t.editor_bg = Rgba::rgb(0x00, 0x2B, 0x36);
        t.gutter_bg = Rgba::rgb(0x00, 0x2B, 0x36);
        t.current_line_bg = Rgba::rgb(0x07, 0x36, 0x42);
        t.menu_bar_bg = Rgba::rgb(0x00, 0x21, 0x2B);
        t.menu_bg = Rgba::rgb(0x07, 0x36, 0x42);
        t.menu_hover_bg = Rgba::rgb(0x0E, 0x4A, 0x5A);
        t.tab_bar_bg = Rgba::rgb(0x00, 0x21, 0x2B);
        t.tab_active_bg = Rgba::rgb(0x00, 0x2B, 0x36);
        t.panel_bg = Rgba::rgb(0x07, 0x36, 0x42);
        t.status_bar_bg = Rgba::rgb(0x00, 0x21, 0x2B);
        t.syntax_theme_name = "Dark (Solarized)".into();
        t.syntax = SyntaxPalette::solarized_dark();
        t
    }

    pub fn by_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "light" | "light (clean)" | "github" | "inspiredgithub" => Self::light_clean(),
            "monokai" | "dark (monokai)" => Self::dark_monokai(),
            "solarized-dark" | "dark (solarized)" | "solarized (dark)" => Self::solarized_dark(),
            "solarized-light" | "light (solarized)" | "solarized (light)" => {
                Self::solarized_light()
            }
            _ => Self::dark_mariana(),
        }
    }

    /// What the user can choose from.
    pub fn choices() -> &'static [&'static str] {
        &[
            AUTO_THEME,
            "Dark (Mariana)",
            "Dark (Monokai)",
            "Dark (Solarized)",
            "Light (Clean)",
            "Light (Solarized)",
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub start_byte: usize,
    pub end_byte: usize,
    pub fg: Rgba,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyntaxKind {
    PlainText,
    IniConfig,
    Json,
    Yaml,
    Toml,
    ShellEnv,
    Markdown,
    XmlHtml,
    Rust,
    Python,
    JavaScript,
    CCpp,
    Go,
    Sql,
}

impl SyntaxKind {
    const ALL_NAMES: &'static [&'static str] = &[
        "C / C++",
        "Go",
        "INI / Config",
        "JavaScript / TypeScript",
        "JSON",
        "Markdown",
        "Plain Text",
        "Python",
        "Rust",
        "Shell / Env",
        "SQL",
        "TOML",
        "XML / HTML",
        "YAML",
    ];

    fn canonical_name(self) -> &'static str {
        match self {
            Self::PlainText => "Plain Text",
            Self::IniConfig => "INI / Config",
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::ShellEnv => "Shell / Env",
            Self::Markdown => "Markdown",
            Self::XmlHtml => "XML / HTML",
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::JavaScript => "JavaScript / TypeScript",
            Self::CCpp => "C / C++",
            Self::Go => "Go",
            Self::Sql => "SQL",
        }
    }

    fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "plain text" | "plaintext" | "text" | "none" | "off" => Self::PlainText,
            "ini / config" | "ini" | "config" | "git config" | "gitconfig" | "properties"
            | "java properties" | "conf" | "cfg" => Self::IniConfig,
            "json" | "jsonc" => Self::Json,
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            "shell / env"
            | "shell"
            | "bash"
            | "sh"
            | "zsh"
            | "env"
            | "dotenv"
            | "bourne again shell (bash)"
            | "makefile"
            | "dockerfile" => Self::ShellEnv,
            "markdown" | "md" => Self::Markdown,
            "xml / html" | "xml" | "html" | "svg" => Self::XmlHtml,
            "rust" | "rs" => Self::Rust,
            "python" | "py" => Self::Python,
            "javascript / typescript" | "javascript" | "typescript" | "js" | "ts" => {
                Self::JavaScript
            }
            "c / c++" | "c" | "c++" | "cpp" => Self::CCpp,
            "go" | "golang" => Self::Go,
            "sql" => Self::Sql,
            _ => Self::PlainText,
        }
    }
}

/// Zero-dependency, zero-allocation-startup syntax registry & detector.
pub struct SyntaxManager {
    activated: AtomicBool,
}

impl Default for SyntaxManager {
    fn default() -> Self {
        Self::new()
    }
}

const WRAPPER_SUFFIXES: &[&str] = &[
    "sample", "example", "dist", "default", "bak", "orig", "old", "new", "tmpl", "template", "in",
];

impl SyntaxManager {
    pub fn new() -> Self {
        Self {
            activated: AtomicBool::new(false),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.activated.load(Ordering::Relaxed)
    }

    pub fn available_syntaxes(&self) -> Vec<String> {
        self.activated.store(true, Ordering::Relaxed);
        SyntaxKind::ALL_NAMES
            .iter()
            .map(|&s| s.to_string())
            .collect()
    }

    /// Detect syntax from file path (stripping `.sample`/`.example`/`.bak` wrappers) and/or header content.
    pub fn detect_syntax(&self, path: Option<&Path>, head_sample: &str) -> String {
        self.activated.store(true, Ordering::Relaxed);
        self.detect_kind(path, head_sample)
            .canonical_name()
            .to_string()
    }

    fn detect_kind(&self, path: Option<&Path>, head_sample: &str) -> SyntaxKind {
        if let Some(p) = path {
            if let Some(raw_name) = p.file_name().and_then(|n| n.to_str()) {
                let lower_raw = raw_name.to_ascii_lowercase();

                // `.env`, `.env.local`, `.env.sample`, `.env.production`, etc.
                if lower_raw == ".env" || lower_raw.starts_with(".env.") {
                    return SyntaxKind::ShellEnv;
                }

                // Strip wrapper suffixes such as `.sample`, `.example`, `.dist`, `.bak`
                let unwrapped = strip_wrapper_extensions(&lower_raw);
                let had_wrapper = unwrapped.len() != lower_raw.len();

                // Check extension of the unwrapped filename
                if let Some(dot_pos) = unwrapped.rfind('.') {
                    let ext = &unwrapped[dot_pos + 1..];
                    if ext == "log" {
                        return SyntaxKind::PlainText;
                    }
                    if ext == "lock" {
                        if unwrapped == "cargo.lock"
                            || unwrapped == "poetry.lock"
                            || unwrapped == "pipfile.lock" && looks_like_toml(head_sample)
                        {
                            return SyntaxKind::Toml;
                        }
                        if let Some(k) = detect_from_content(head_sample) {
                            return k;
                        }
                    }
                    if let Some(kind) = kind_from_extension(ext) {
                        return kind;
                    }
                }

                // Check well-known extensionless / dotfile config names
                match unwrapped {
                    "makefile" | "gnumakefile" | "dockerfile" | "containerfile" | ".bashrc"
                    | ".bash_profile" | ".bash_aliases" | ".zshrc" | ".zprofile" | ".profile" => {
                        return SyntaxKind::ShellEnv;
                    }
                    "cargo.lock" | "pipfile" => return SyntaxKind::Toml,
                    ".prettierrc" | ".eslintrc" | ".babelrc" => {
                        return detect_from_content(head_sample).unwrap_or(SyntaxKind::Json);
                    }
                    "config" | ".gitconfig" | ".gitmodules" | ".editorconfig" | ".npmrc"
                    | ".yarnrc" | ".curlrc" | ".wgetrc" | "sshd_config" | "ssh_config"
                    | "hosts" | "fstab" | "resolv.conf" => {
                        // `config` can also be `~/.kube/config` (YAML) or JSON; let content refine it first!
                        if let Some(k) = detect_from_content(head_sample) {
                            return k;
                        }
                        return SyntaxKind::IniConfig;
                    }
                    _ => {}
                }

                // Dotfiles ending in `rc` or `config` (e.g. `.inputrc`, `.screenrc`, `.myconfig`)
                if (unwrapped.ends_with("rc")
                    || unwrapped.ends_with("config")
                    || unwrapped.ends_with("conf"))
                    && !unwrapped.is_empty()
                {
                    if let Some(k) = detect_from_content(head_sample) {
                        return k;
                    }
                    return SyntaxKind::IniConfig;
                }

                // Any `foo.sample` / `foo.example` file with recognizable config content
                if had_wrapper {
                    if let Some(k) = detect_from_content(head_sample) {
                        return k;
                    }
                    return SyntaxKind::IniConfig;
                }
            }
        }

        detect_from_content(head_sample).unwrap_or(SyntaxKind::PlainText)
    }
}

fn strip_wrapper_extensions(mut name: &str) -> &str {
    while let Some(dot) = name.rfind('.') {
        if dot == 0 {
            break;
        }
        let ext = &name[dot + 1..];
        if WRAPPER_SUFFIXES.contains(&ext) {
            name = &name[..dot];
        } else {
            break;
        }
    }
    name
}

fn kind_from_extension(ext: &str) -> Option<SyntaxKind> {
    Some(match ext {
        "json"
        | "jsonc"
        | "jsonl"
        | "geojson"
        | "har"
        | "sublime-settings"
        | "sublime-menu"
        | "sublime-keymap"
        | "sublime-mousemap"
        | "sublime-theme"
        | "sublime-build"
        | "sublime-project"
        | "sublime-completions"
        | "sublime-commands"
        | "sublime-macro"
        | "sublime-color-scheme" => SyntaxKind::Json,
        "yaml" | "yml" | "sublime-syntax" | "clang-format" | "clang-tidy" => SyntaxKind::Yaml,
        "toml" => SyntaxKind::Toml,
        "ini" | "cfg" | "conf" | "gitconfig" | "gitmodules" | "properties" | "editorconfig"
        | "service" | "socket" | "timer" | "mount" | "target" | "path" | "desktop" | "inf"
        | "reg" | "prefs" | "cnf" => SyntaxKind::IniConfig,
        "env" | "sh" | "bash" | "zsh" | "ksh" | "fish" | "ash" | "mk" => SyntaxKind::ShellEnv,
        "md" | "markdown" | "mdown" | "mkd" => SyntaxKind::Markdown,
        "xml" | "html" | "htm" | "xhtml" | "svg" | "plist" | "csproj" | "fsproj" | "vbproj"
        | "props" | "targets" | "ui" | "glade" | "qrc" | "xsl" | "xslt" | "rss" | "atom" => {
            SyntaxKind::XmlHtml
        }
        "rs" => SyntaxKind::Rust,
        "py" | "pyi" | "pyw" => SyntaxKind::Python,
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => SyntaxKind::JavaScript,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hxx" | "ino" => SyntaxKind::CCpp,
        "go" => SyntaxKind::Go,
        "sql" => SyntaxKind::Sql,
        _ => return None,
    })
}

fn looks_like_toml(sample: &str) -> bool {
    for raw in sample.lines().take(24) {
        let t = raw.trim();
        if t.starts_with("[[") && t.ends_with("]]") {
            return true;
        }
    }
    false
}

fn detect_from_content(sample: &str) -> Option<SyntaxKind> {
    if sample.is_empty() {
        return None;
    }
    let first_line = sample.lines().next().unwrap_or("").trim();

    // 1. Shebangs & XML/HTML declarations
    if first_line.starts_with("#!") {
        let low = first_line.to_ascii_lowercase();
        if low.contains("python") {
            return Some(SyntaxKind::Python);
        }
        if low.contains("node") || low.contains("deno") || low.contains("bun") {
            return Some(SyntaxKind::JavaScript);
        }
        if low.contains("sh") || low.contains("bash") || low.contains("zsh") || low.contains("env")
        {
            return Some(SyntaxKind::ShellEnv);
        }
    }
    let low_first = first_line.to_ascii_lowercase();
    if low_first.starts_with("<?xml")
        || low_first.starts_with("<!doctype html")
        || low_first.starts_with("<html")
        || low_first.starts_with("<svg")
    {
        return Some(SyntaxKind::XmlHtml);
    }

    // 2. Inspect first non-empty, non-comment lines for JSON, YAML, TOML, or INI/Config structure
    let mut saw_yaml_doc_marker = false;
    let mut section_headers = 0usize;
    let mut toml_array_tables = 0usize;
    let mut eq_pairs = 0usize;
    let mut yaml_colon_pairs = 0usize;
    let mut checked_first_token = false;

    for raw in sample.lines().take(32) {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') || t.starts_with("//") {
            continue;
        }

        if !checked_first_token {
            checked_first_token = true;
            if t.starts_with('{') {
                return Some(SyntaxKind::Json);
            }
            if t == "---" || t.starts_with("--- ") {
                saw_yaml_doc_marker = true;
                continue;
            }
            // JSON array of objects/strings/numbers vs INI `[section]`
            if t.starts_with('[')
                && !is_section_header_line(t)
                && (t == "["
                    || t.starts_with("[{")
                    || t.starts_with("[\"")
                    || (t.starts_with("[[") && !t.ends_with("]]")))
            {
                return Some(SyntaxKind::Json);
            }
        }

        if t.starts_with("[[") && t.ends_with("]]") && t.len() > 4 {
            toml_array_tables += 1;
            continue;
        }
        if is_section_header_line(t) {
            section_headers += 1;
            continue;
        }
        if has_unquoted_eq_assignment(t) {
            eq_pairs += 1;
            continue;
        }
        if has_yaml_mapping_colon(t) {
            yaml_colon_pairs += 1;
        }
    }

    if toml_array_tables > 0 {
        return Some(SyntaxKind::Toml);
    }
    if section_headers > 0 {
        return Some(SyntaxKind::IniConfig);
    }
    if saw_yaml_doc_marker && (yaml_colon_pairs > 0 || eq_pairs == 0) {
        return Some(SyntaxKind::Yaml);
    }
    if yaml_colon_pairs >= 2 && eq_pairs == 0 {
        return Some(SyntaxKind::Yaml);
    }
    if eq_pairs >= 2 {
        return Some(SyntaxKind::IniConfig);
    }

    None
}

fn is_section_header_line(trimmed: &str) -> bool {
    if !trimmed.starts_with('[') {
        return false;
    }
    let Some(close) = trimmed.find(']') else {
        return false;
    };
    if close <= 1 {
        return false;
    }
    let inner = trimmed[1..close].trim();
    if inner.is_empty() || inner.contains(',') || inner.contains('{') || inner.contains(':') {
        return false;
    }
    let first = inner.as_bytes()[0];
    if !(first.is_ascii_alphabetic() || first == b'_' || first == b'.') {
        return false;
    }
    let rest = trimmed[close + 1..].trim();
    rest.is_empty() || rest.starts_with('#') || rest.starts_with(';')
}

fn has_unquoted_eq_assignment(trimmed: &str) -> bool {
    let Some(eq) = trimmed.find('=') else {
        return false;
    };
    if eq == 0 {
        return false;
    }
    let key = trimmed[..eq].trim();
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b' '))
        && key.bytes().any(|b| b.is_ascii_alphabetic())
}

fn has_yaml_mapping_colon(trimmed: &str) -> bool {
    let s = trimmed.strip_prefix("- ").unwrap_or(trimmed).trim_start();
    let Some(colon) = s.find(':') else {
        return false;
    };
    if colon == 0 {
        return false;
    }
    let key = &s[..colon];
    let after = &s[colon + 1..];
    let valid_after = after.is_empty() || after.starts_with(' ') || after.starts_with('\t');
    let valid_key = key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/'));
    valid_after && valid_key
}

/// Compact 4-byte per-line lexer state stored at checkpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LineState {
    #[default]
    Normal,
    BlockComment,
    HtmlComment,
    TripleDoubleQuote,
    TripleSingleQuote,
    MarkdownCodeFence,
    YamlBlockScalar(u16),
}

/// Incremental per-document syntax highlight state cache.
#[derive(Debug, Clone)]
pub struct SyntaxCache {
    syntax_name: String,
    kind: SyntaxKind,
    theme_name: String,
    palette: SyntaxPalette,
    /// Checkpoint `LineState` at line `i * CHECKPOINT_STRIDE`.
    checkpoints: Vec<LineState>,
    /// Line-by-line cached spans (cleared on invalidation).
    line_spans: Vec<Option<Vec<HighlightSpan>>>,
}

const CHECKPOINT_STRIDE: usize = 64;
const MAX_HIGHLIGHT_LINE_BYTES: usize = 8192;

impl SyntaxCache {
    pub fn new(syntax_name: String, theme_name: String) -> Self {
        let kind = SyntaxKind::from_name(&syntax_name);
        let palette = SyntaxPalette::by_name(&theme_name);
        Self {
            syntax_name,
            kind,
            theme_name,
            palette,
            checkpoints: Vec::new(),
            line_spans: Vec::new(),
        }
    }

    pub fn reset(&mut self, syntax_name: String, theme_name: String) {
        self.kind = SyntaxKind::from_name(&syntax_name);
        self.palette = SyntaxPalette::by_name(&theme_name);
        self.syntax_name = syntax_name;
        self.theme_name = theme_name;
        self.checkpoints.clear();
        self.line_spans.clear();
    }

    pub fn invalidate_from(&mut self, line_idx: usize) {
        let cp_keep = (line_idx / CHECKPOINT_STRIDE) + 1;
        if self.checkpoints.len() > cp_keep {
            self.checkpoints.truncate(cp_keep);
        }
        if self.line_spans.len() > line_idx {
            self.line_spans.truncate(line_idx);
        }
    }

    /// Highlight a single line (advancing 4-byte `LineState` lazily from the nearest checkpoint).
    pub fn highlight_line<F>(
        &mut self,
        line_idx: usize,
        mut get_line_with_nl: F,
        manager: &SyntaxManager,
        fallback_fg: Rgba,
    ) -> &[HighlightSpan]
    where
        F: FnMut(usize) -> String,
    {
        if line_idx < self.line_spans.len() && self.line_spans[line_idx].is_some() {
            return self.line_spans[line_idx].as_deref().unwrap_or(&[]);
        }

        if self.kind == SyntaxKind::PlainText {
            if self.line_spans.len() <= line_idx {
                self.line_spans.resize(line_idx + 1, None);
            }
            let raw = get_line_with_nl(line_idx);
            let clean = strip_eol(&raw);
            self.line_spans[line_idx] = Some(if clean.is_empty() {
                Vec::new()
            } else {
                vec![HighlightSpan {
                    start_byte: 0,
                    end_byte: clean.len(),
                    fg: fallback_fg,
                    bold: false,
                    italic: false,
                }]
            });
            return self.line_spans[line_idx].as_deref().unwrap_or(&[]);
        }

        manager.activated.store(true, Ordering::Relaxed);

        if self.checkpoints.is_empty() {
            self.checkpoints.push(LineState::Normal);
        }

        let target_cp = line_idx / CHECKPOINT_STRIDE;
        let start_cp = target_cp.min(self.checkpoints.len() - 1);
        let mut state = self.checkpoints[start_cp];
        let start_line = start_cp * CHECKPOINT_STRIDE;

        if self.line_spans.len() <= line_idx {
            self.line_spans.resize(line_idx + 1, None);
        }

        for cur in start_line..=line_idx {
            let raw = get_line_with_nl(cur);
            let line = strip_eol(&raw);
            let want_spans = cur + CHECKPOINT_STRIDE > line_idx && self.line_spans[cur].is_none();

            if line.len() > MAX_HIGHLIGHT_LINE_BYTES {
                if want_spans {
                    self.line_spans[cur] = Some(vec![HighlightSpan {
                        start_byte: 0,
                        end_byte: line.len(),
                        fg: fallback_fg,
                        bold: false,
                        italic: false,
                    }]);
                }
            } else if want_spans {
                let mut spans = Vec::with_capacity(12);
                state = tokenize_line(
                    self.kind,
                    line,
                    state,
                    &self.palette,
                    fallback_fg,
                    &mut spans,
                );
                self.line_spans[cur] = Some(spans);
            } else {
                let mut sink = Vec::new();
                state = tokenize_line(
                    self.kind,
                    line,
                    state,
                    &self.palette,
                    fallback_fg,
                    &mut sink,
                );
            }

            let next_line = cur + 1;
            if next_line % CHECKPOINT_STRIDE == 0 {
                let next_cp = next_line / CHECKPOINT_STRIDE;
                if next_cp == self.checkpoints.len() {
                    self.checkpoints.push(state);
                }
            }
        }

        self.line_spans[line_idx].as_deref().unwrap_or(&[])
    }
}

fn strip_eol(mut s: &str) -> &str {
    if let Some(rest) = s.strip_suffix('\n') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('\r') {
        s = rest;
    }
    s
}

#[inline]
fn push_span(
    spans: &mut Vec<HighlightSpan>,
    start: usize,
    end: usize,
    fg: Rgba,
    bold: bool,
    italic: bool,
) {
    if start >= end {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.end_byte == start && last.fg == fg && last.bold == bold && last.italic == italic {
            last.end_byte = end;
            return;
        }
    }
    spans.push(HighlightSpan {
        start_byte: start,
        end_byte: end,
        fg,
        bold,
        italic,
    });
}

fn tokenize_line(
    kind: SyntaxKind,
    line: &str,
    state: LineState,
    p: &SyntaxPalette,
    fg: Rgba,
    spans: &mut Vec<HighlightSpan>,
) -> LineState {
    if line.is_empty() {
        return state;
    }
    match kind {
        SyntaxKind::PlainText => {
            push_span(spans, 0, line.len(), fg, false, false);
            LineState::Normal
        }
        SyntaxKind::IniConfig => {
            tokenize_ini_config(line, p, fg, spans);
            LineState::Normal
        }
        SyntaxKind::Json => tokenize_json(line, state, p, spans),
        SyntaxKind::Yaml => tokenize_yaml(line, state, p, spans),
        SyntaxKind::Toml => tokenize_toml(line, state, p, spans),
        SyntaxKind::ShellEnv => {
            tokenize_shell_env(line, p, fg, spans);
            LineState::Normal
        }
        SyntaxKind::Markdown => tokenize_markdown(line, state, p, fg, spans),
        SyntaxKind::XmlHtml => tokenize_xml_html(line, state, p, fg, spans),
        SyntaxKind::Rust => tokenize_code(line, state, p, fg, &RUST_SPEC, spans),
        SyntaxKind::Python => tokenize_code(line, state, p, fg, &PYTHON_SPEC, spans),
        SyntaxKind::JavaScript => tokenize_code(line, state, p, fg, &JS_SPEC, spans),
        SyntaxKind::CCpp => tokenize_code(line, state, p, fg, &C_SPEC, spans),
        SyntaxKind::Go => tokenize_code(line, state, p, fg, &GO_SPEC, spans),
        SyntaxKind::Sql => tokenize_code(line, state, p, fg, &SQL_SPEC, spans),
    }
}

// ---------------------------------------------------------------------------
// 1. INI / Git Config / .conf / .cfg / .properties / systemd
// ---------------------------------------------------------------------------

fn tokenize_ini_config(line: &str, p: &SyntaxPalette, fg: Rgba, spans: &mut Vec<HighlightSpan>) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let ws = skip_ws(bytes, 0);
    if ws >= len {
        return;
    }

    // Full-line comment (`#` or `;`)
    if bytes[ws] == b'#' || bytes[ws] == b';' {
        push_span(spans, ws, len, p.comment, false, true);
        return;
    }

    // Section header: `[core]`, `[remote "origin"]`, `[branch "main"]`
    if bytes[ws] == b'[' {
        let mut i = ws;
        push_span(spans, i, i + 1, p.section, false, false);
        i += 1;
        while i < len {
            let b = bytes[i];
            if b == b']' {
                push_span(spans, i, i + 1, p.section, false, false);
                i += 1;
                let rem = skip_ws(bytes, i);
                if rem < len && (bytes[rem] == b'#' || bytes[rem] == b';') {
                    push_span(spans, rem, len, p.comment, false, true);
                } else if rem < len {
                    push_span(spans, rem, len, fg, false, false);
                }
                break;
            } else if b == b'"' || b == b'\'' {
                i = scan_quoted_string(line, i, p.string_quote, p.string, p.escape, spans);
            } else {
                let start = i;
                while i < len && bytes[i] != b']' && bytes[i] != b'"' && bytes[i] != b'\'' {
                    i = next_char_boundary(line, i);
                }
                push_span(spans, start, i, p.section, false, false);
            }
        }
        return;
    }

    // Split trailing inline `#` or `;` comment (when preceded by whitespace outside quotes and not `#RRGGBB`)
    let code_end = find_inline_comment(line, ws, true);

    // Look for `=` (primary) or `:` (only when no `=` and key has no spaces/slashes, e.g. `.properties`)
    let sep_pos = find_unquoted_byte(&line[..code_end], ws, b'=').or_else(|| {
        let c = find_unquoted_byte(&line[..code_end], ws, b':')?;
        let key_cand = line[ws..c].trim();
        if !key_cand.is_empty()
            && !key_cand.contains(' ')
            && !key_cand.contains('\t')
            && !key_cand.contains('/')
        {
            Some(c)
        } else {
            None
        }
    });

    if let Some(sep) = sep_pos {
        let key_end = trim_end_ws(bytes, ws, sep);
        push_span(spans, ws, key_end, p.key, false, false);
        push_span(spans, sep, sep + 1, p.punctuation, false, false);

        let val_start = skip_ws(bytes, sep + 1);
        let val_end = trim_end_ws(bytes, val_start, code_end);
        if val_start < val_end {
            tokenize_ini_value(line, val_start, val_end, p, spans);
        }
    } else {
        // Space-separated config directive (e.g. `Host github.com`, `Include /etc/ssh/...`)
        let mut word_end = ws;
        while word_end < code_end && !bytes[word_end].is_ascii_whitespace() {
            word_end = next_char_boundary(line, word_end);
        }
        push_span(spans, ws, word_end, p.key, false, false);
        let arg_start = skip_ws(bytes, word_end);
        let arg_end = trim_end_ws(bytes, arg_start, code_end);
        if arg_start < arg_end {
            tokenize_ini_value(line, arg_start, arg_end, p, spans);
        }
    }

    if code_end < len {
        let c_start = skip_ws(bytes, code_end);
        push_span(spans, c_start, len, p.comment, false, true);
    }
}

fn tokenize_ini_value(
    line: &str,
    start: usize,
    end: usize,
    p: &SyntaxPalette,
    spans: &mut Vec<HighlightSpan>,
) {
    let slice = &line[start..end];
    if is_config_bool(slice) {
        push_span(spans, start, end, p.boolean, false, true);
        return;
    }

    let bytes = line.as_bytes();
    let mut i = start;
    while i < end {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let next =
                scan_quoted_string(&line[..end], i, p.string_quote, p.string, p.escape, spans);
            i = next;
        } else {
            let s = i;
            while i < end && bytes[i] != b'"' && bytes[i] != b'\'' {
                i = next_char_boundary(line, i);
            }
            push_span(spans, s, i, p.string, false, false);
        }
    }
}

fn is_config_bool(s: &str) -> bool {
    s.eq_ignore_ascii_case("true")
        || s.eq_ignore_ascii_case("false")
        || s.eq_ignore_ascii_case("yes")
        || s.eq_ignore_ascii_case("no")
        || s.eq_ignore_ascii_case("on")
        || s.eq_ignore_ascii_case("off")
        || s.eq_ignore_ascii_case("null")
        || s.eq_ignore_ascii_case("none")
}

// ---------------------------------------------------------------------------
// 2. JSON & JSONC (`settings.json`, `keymap.json`, `*.json`)
// ---------------------------------------------------------------------------

fn tokenize_json(
    line: &str,
    mut state: LineState,
    p: &SyntaxPalette,
    spans: &mut Vec<HighlightSpan>,
) -> LineState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    if state == LineState::BlockComment {
        if let Some(rel_end) = line.find("*/") {
            let end = rel_end + 2;
            push_span(spans, 0, end, p.comment, false, true);
            state = LineState::Normal;
            i = end;
        } else {
            push_span(spans, 0, len, p.comment, false, true);
            return LineState::BlockComment;
        }
    }

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // `//` line comment or `#` comment (JSONC)
        if (b == b'/' && i + 1 < len && bytes[i + 1] == b'/') || b == b'#' {
            push_span(spans, i, len, p.comment, false, true);
            break;
        }
        // `/* ... */` block comment (JSONC)
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            if let Some(rel_end) = line[i + 2..].find("*/") {
                let end = i + 2 + rel_end + 2;
                push_span(spans, i, end, p.comment, false, true);
                i = end;
                continue;
            } else {
                push_span(spans, i, len, p.comment, false, true);
                return LineState::BlockComment;
            }
        }
        // Quoted key vs quoted string value
        if b == b'"' {
            let str_end = find_quoted_end(line, i);
            let after_ws = skip_json_ws_and_inline_comments(line, str_end);
            let is_key = after_ws < len && bytes[after_ws] == b':';
            if is_key {
                scan_quoted_string(&line[..str_end], i, p.key, p.key, p.escape, spans);
            } else {
                scan_quoted_string(&line[..str_end], i, p.string, p.string, p.escape, spans);
            }
            i = str_end;
            continue;
        }
        // Structural punctuation
        if matches!(b, b'{' | b'}' | b'[' | b']' | b':' | b',') {
            push_span(spans, i, i + 1, p.punctuation, false, false);
            i += 1;
            continue;
        }
        // Numbers
        if b == b'-' || b.is_ascii_digit() {
            let end = scan_number_end(bytes, i);
            if end > i && !(end == i + 1 && b == b'-') {
                push_span(spans, i, end, p.number, false, false);
                i = end;
                continue;
            }
        }
        // `true`, `false`, `null`
        if b.is_ascii_alphabetic() {
            let end = scan_ident_end(bytes, i);
            let word = &line[i..end];
            if matches!(word, "true" | "false" | "null") {
                push_span(spans, i, end, p.boolean, false, true);
            } else {
                push_span(spans, i, end, p.operator, false, false);
            }
            i = end;
            continue;
        }

        let next = next_char_boundary(line, i);
        push_span(spans, i, next, p.punctuation, false, false);
        i = next;
    }

    state
}

fn skip_json_ws_and_inline_comments(line: &str, mut i: usize) -> usize {
    let bytes = line.as_bytes();
    let len = bytes.len();
    loop {
        i = skip_ws(bytes, i);
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            if let Some(rel) = line[i + 2..].find("*/") {
                i = i + 2 + rel + 2;
                continue;
            }
        }
        break;
    }
    i
}

// ---------------------------------------------------------------------------
// 3. YAML (`*.yaml`, `*.yml`, Kubernetes, Docker Compose, GitHub Actions)
// ---------------------------------------------------------------------------

fn tokenize_yaml(
    line: &str,
    mut state: LineState,
    p: &SyntaxPalette,
    spans: &mut Vec<HighlightSpan>,
) -> LineState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let indent = count_visual_indent(bytes);
    let ws = skip_ws(bytes, 0);
    if ws >= len {
        return state;
    }

    // Active multi-line block scalar (`|` or `>`)
    if let LineState::YamlBlockScalar(min_indent) = state {
        if indent >= min_indent as usize {
            push_span(spans, ws, len, p.string, false, false);
            return state;
        }
        state = LineState::Normal;
    }

    // Full-line comment
    if bytes[ws] == b'#' {
        push_span(spans, ws, len, p.comment, false, true);
        return state;
    }

    // Document boundary markers `---` or `...`
    if (line[ws..].starts_with("---") || line[ws..].starts_with("..."))
        && (ws + 3 == len || bytes[ws + 3].is_ascii_whitespace() || bytes[ws + 3] == b'#')
    {
        push_span(spans, ws, ws + 3, p.operator, false, false);
        let rest = skip_ws(bytes, ws + 3);
        if rest < len {
            if bytes[rest] == b'#' {
                push_span(spans, rest, len, p.comment, false, true);
            } else {
                tokenize_yaml_value(line, rest, len, indent, p, &mut state, spans);
            }
        }
        return state;
    }

    let mut cur = ws;

    // Leading sequence bullet(s): `- ` or bare `-` at EOL (supports `- - item` and `- key: val`)
    while cur < len
        && bytes[cur] == b'-'
        && (cur + 1 == len || bytes[cur + 1].is_ascii_whitespace())
    {
        push_span(spans, cur, cur + 1, p.operator, false, false);
        cur = skip_ws(bytes, cur + 1);
    }
    if cur >= len {
        return state;
    }
    if bytes[cur] == b'#' {
        push_span(spans, cur, len, p.comment, false, true);
        return state;
    }

    // Find trailing inline `#` comment outside quotes
    let code_end = find_inline_comment(line, cur, false);

    // Check for mapping `key:` at `cur`
    if let Some((key_end, colon_pos)) = find_yaml_mapping_key(line, cur, code_end) {
        if bytes[cur] == b'"' || bytes[cur] == b'\'' {
            scan_quoted_string(&line[..key_end], cur, p.key, p.key, p.escape, spans);
        } else {
            push_span(spans, cur, key_end, p.key, false, false);
        }
        push_span(spans, colon_pos, colon_pos + 1, p.punctuation, false, false);

        let val_start = skip_ws(bytes, colon_pos + 1);
        let val_end = trim_end_ws(bytes, val_start, code_end);
        if val_start < val_end {
            tokenize_yaml_value(line, val_start, val_end, indent, p, &mut state, spans);
        }
    } else {
        let val_end = trim_end_ws(bytes, cur, code_end);
        if cur < val_end {
            tokenize_yaml_value(line, cur, val_end, indent, p, &mut state, spans);
        }
    }

    if code_end < len {
        let c_start = skip_ws(bytes, code_end);
        push_span(spans, c_start, len, p.comment, false, true);
    }

    state
}

fn find_yaml_mapping_key(line: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    if start >= end {
        return None;
    }
    let bytes = line.as_bytes();
    if bytes[start] == b'[' || bytes[start] == b'{' {
        return None;
    }
    if bytes[start] == b'"' || bytes[start] == b'\'' {
        let q_end = find_quoted_end_With_quote(&line[..end], start, bytes[start]);
        let after = skip_ws(bytes, q_end);
        if after < end
            && bytes[after] == b':'
            && (after + 1 == end || bytes[after + 1].is_ascii_whitespace())
        {
            return Some((q_end, after));
        }
        return None;
    }

    let mut i = start;
    while i < end {
        if bytes[i] == b':' && (i + 1 == end || bytes[i + 1].is_ascii_whitespace()) {
            let key_end = trim_end_ws(bytes, start, i);
            if key_end > start {
                return Some((key_end, i));
            }
            return None;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            return None;
        }
        i = next_char_boundary(line, i);
    }
    None
}

fn tokenize_yaml_value(
    line: &str,
    mut start: usize,
    end: usize,
    line_indent: usize,
    p: &SyntaxPalette,
    state: &mut LineState,
    spans: &mut Vec<HighlightSpan>,
) {
    let bytes = line.as_bytes();

    // Leading anchors (`&name`), aliases (`*name`), and tags (`!!str`, `!Custom`)
    while start < end {
        let b = bytes[start];
        if b == b'&' || b == b'*' {
            let mut e = start + 1;
            while e < end
                && !bytes[e].is_ascii_whitespace()
                && !matches!(bytes[e], b',' | b']' | b'}')
            {
                e = next_char_boundary(line, e);
            }
            if e > start + 1 {
                push_span(spans, start, e, p.func, false, false);
                start = skip_ws(bytes, e);
                continue;
            }
        } else if b == b'!' {
            let mut e = start + 1;
            while e < end && !bytes[e].is_ascii_whitespace() {
                e = next_char_boundary(line, e);
            }
            push_span(spans, start, e, p.type_name, false, false);
            start = skip_ws(bytes, e);
            continue;
        }
        break;
    }

    if start >= end {
        return;
    }

    let rest = &line[start..end];

    // Block scalar indicator (`|`, `|-`, `|+`, `>`, `>-`, `>+`, `|2`)
    if is_yaml_block_scalar_header(rest) {
        push_span(spans, start, end, p.operator, false, false);
        *state = LineState::YamlBlockScalar((line_indent + 1) as u16);
        return;
    }

    // Flow collection (`[ ... ]` or `{ ... }`)
    if bytes[start] == b'[' || bytes[start] == b'{' {
        tokenize_yaml_flow(line, start, end, p, spans);
        return;
    }

    // Single complete quoted string
    if bytes[start] == b'"' || bytes[start] == b'\'' {
        let q_end = scan_quoted_string(&line[..end], start, p.string, p.string, p.escape, spans);
        if q_end < end {
            push_span(spans, q_end, end, p.string, false, false);
        }
        return;
    }

    // Plain scalar: boolean/null, numeric literal, or unquoted string (with `${...}` interpolation)
    if is_yaml_bool_or_null(rest) {
        push_span(spans, start, end, p.boolean, false, true);
    } else if is_yaml_number(rest) {
        push_span(spans, start, end, p.number, false, false);
    } else {
        tokenize_unquoted_with_vars(line, start, end, p, spans);
    }
}

fn tokenize_yaml_flow(
    line: &str,
    start: usize,
    end: usize,
    p: &SyntaxPalette,
    spans: &mut Vec<HighlightSpan>,
) {
    let bytes = line.as_bytes();
    let mut i = start;
    while i < end {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if matches!(b, b'[' | b']' | b'{' | b'}' | b',' | b':') {
            push_span(spans, i, i + 1, p.punctuation, false, false);
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            let q_end = find_quoted_end_With_quote(&line[..end], i, b);
            let after = skip_ws(bytes, q_end);
            let is_key = after < end && bytes[after] == b':';
            let col = if is_key { p.key } else { p.string };
            scan_quoted_string(&line[..q_end], i, col, col, p.escape, spans);
            i = q_end;
            continue;
        }
        let tok_start = i;
        while i < end && !matches!(bytes[i], b'[' | b']' | b'{' | b'}' | b',' | b'"' | b'\'') {
            if bytes[i] == b':'
                && (i + 1 == end
                    || bytes[i + 1].is_ascii_whitespace()
                    || matches!(bytes[i + 1], b',' | b'}' | b']'))
            {
                break;
            }
            i = next_char_boundary(line, i);
        }
        let tok_end = trim_end_ws(bytes, tok_start, i);
        if tok_end > tok_start {
            let after = skip_ws(bytes, i);
            let tok = &line[tok_start..tok_end];
            if after < end && bytes[after] == b':' {
                push_span(spans, tok_start, tok_end, p.key, false, false);
            } else if is_yaml_bool_or_null(tok) {
                push_span(spans, tok_start, tok_end, p.boolean, false, true);
            } else if is_yaml_number(tok) {
                push_span(spans, tok_start, tok_end, p.number, false, false);
            } else {
                push_span(spans, tok_start, tok_end, p.string, false, false);
            }
        }
    }
}

fn tokenize_unquoted_with_vars(
    line: &str,
    start: usize,
    end: usize,
    p: &SyntaxPalette,
    spans: &mut Vec<HighlightSpan>,
) {
    let bytes = line.as_bytes();
    let mut i = start;
    let mut seg_start = start;
    while i < end {
        if bytes[i] == b'$' && i + 1 < end && bytes[i + 1] == b'{' {
            push_span(spans, seg_start, i, p.string, false, false);
            let double = i + 2 < end && bytes[i + 2] == b'{';
            let close_pat = if double { "}}" } else { "}" };
            if let Some(rel) = line[i..end].find(close_pat) {
                let v_end = i + rel + close_pat.len();
                push_span(spans, i, v_end, p.func, false, false);
                i = v_end;
                seg_start = i;
                continue;
            }
        }
        i = next_char_boundary(line, i);
    }
    push_span(spans, seg_start, end, p.string, false, false);
}

fn is_yaml_block_scalar_header(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || (b[0] != b'|' && b[0] != b'>') {
        return false;
    }
    b[1..]
        .iter()
        .all(|&c| c == b'-' || c == b'+' || c.is_ascii_digit())
}

fn is_yaml_bool_or_null(s: &str) -> bool {
    s == "~"
        || s.eq_ignore_ascii_case("true")
        || s.eq_ignore_ascii_case("false")
        || s.eq_ignore_ascii_case("null")
        || s.eq_ignore_ascii_case("yes")
        || s.eq_ignore_ascii_case("no")
        || s.eq_ignore_ascii_case("on")
        || s.eq_ignore_ascii_case("off")
}

fn is_yaml_number(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let low = s.to_ascii_lowercase();
    if matches!(low.as_str(), ".inf" | "+.inf" | "-.inf" | ".nan") {
        return true;
    }
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    if s.is_empty() {
        return false;
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_');
    }
    if let Some(oct) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
        return !oct.is_empty() && oct.bytes().all(|b| (b'0'..=b'7').contains(&b) || b == b'_');
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            digits += 1;
        } else if b == b'_' {
            // digit separator
        } else if b == b'.' {
            dots += 1;
            if dots > 1 {
                return false; // e.g. `1.2.3` semver or IP address is a string, not a number
            }
        } else if b == b'e' || b == b'E' {
            if digits == 0 {
                return false;
            }
            i += 1;
            if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                i += 1;
            }
            return i < bytes.len() && bytes[i..].iter().all(|c| c.is_ascii_digit() || *c == b'_');
        } else {
            return false;
        }
        i += 1;
    }
    digits > 0
}

// ---------------------------------------------------------------------------
// 4. TOML (`Cargo.toml`, `Cargo.lock`, `pyproject.toml`)
// ---------------------------------------------------------------------------

fn tokenize_toml(
    line: &str,
    mut state: LineState,
    p: &SyntaxPalette,
    spans: &mut Vec<HighlightSpan>,
) -> LineState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    // Multi-line `"""..."""` or `'''...'''`
    if state == LineState::TripleDoubleQuote || state == LineState::TripleSingleQuote {
        let delim = if state == LineState::TripleDoubleQuote {
            "\"\"\""
        } else {
            "'''"
        };
        if let Some(rel) = line.find(delim) {
            let end = rel + 3;
            push_span(spans, 0, end, p.string, false, false);
            state = LineState::Normal;
            i = end;
        } else {
            push_span(spans, 0, len, p.string, false, false);
            return state;
        }
    }

    let ws = skip_ws(bytes, i);
    if ws >= len {
        return state;
    }
    if bytes[ws] == b'#' {
        push_span(spans, ws, len, p.comment, false, true);
        return state;
    }

    // Table header `[package]` or `[[bin]]`
    if i == 0 && bytes[ws] == b'[' {
        let mut cur = ws;
        while cur < len {
            let b = bytes[cur];
            if b == b'#' {
                push_span(spans, cur, len, p.comment, false, true);
                return state;
            } else if b == b'"' || b == b'\'' {
                cur = scan_quoted_string(line, cur, p.string_quote, p.string, p.escape, spans);
            } else {
                let s = cur;
                while cur < len && !matches!(bytes[cur], b'#' | b'"' | b'\'') {
                    cur = next_char_boundary(line, cur);
                }
                push_span(spans, s, cur, p.section, false, false);
            }
        }
        return state;
    }

    tokenize_toml_expr(line, ws, len, true, p, &mut state, spans);
    state
}

fn tokenize_toml_expr(
    line: &str,
    mut i: usize,
    end: usize,
    expect_key_at_start: bool,
    p: &SyntaxPalette,
    state: &mut LineState,
    spans: &mut Vec<HighlightSpan>,
) {
    let bytes = line.as_bytes();
    let mut can_be_key = expect_key_at_start;
    let mut brace_depth = 0usize;

    while i < end {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' {
            push_span(spans, i, end, p.comment, false, true);
            break;
        }
        // Triple-quoted strings
        if i + 2 < end && (&line[i..i + 3] == "\"\"\"" || &line[i..i + 3] == "'''") {
            let is_dbl = bytes[i] == b'"';
            let delim = if is_dbl { "\"\"\"" } else { "'''" };
            if let Some(rel) = line[i + 3..end].find(delim) {
                let s_end = i + 3 + rel + 3;
                push_span(spans, i, s_end, p.string, false, false);
                i = s_end;
                can_be_key = false;
                continue;
            } else {
                push_span(spans, i, end, p.string, false, false);
                *state = if is_dbl {
                    LineState::TripleDoubleQuote
                } else {
                    LineState::TripleSingleQuote
                };
                return;
            }
        }
        // Single/double quoted strings (can also be quoted keys before `=`)
        if b == b'"' || b == b'\'' {
            let q_end = find_quoted_end_With_quote(&line[..end], i, b);
            let after = skip_ws(bytes, q_end);
            let is_key =
                can_be_key && after < end && (bytes[after] == b'=' || bytes[after] == b'.');
            let col = if is_key { p.key } else { p.string };
            scan_quoted_string(&line[..q_end], i, col, col, p.escape, spans);
            i = q_end;
            if !is_key {
                can_be_key = false;
            }
            continue;
        }
        if b == b'{' {
            push_span(spans, i, i + 1, p.punctuation, false, false);
            brace_depth += 1;
            can_be_key = true;
            i += 1;
            continue;
        }
        if b == b'}' {
            push_span(spans, i, i + 1, p.punctuation, false, false);
            brace_depth = brace_depth.saturating_sub(1);
            can_be_key = false;
            i += 1;
            continue;
        }
        if b == b',' {
            push_span(spans, i, i + 1, p.punctuation, false, false);
            can_be_key = brace_depth > 0;
            i += 1;
            continue;
        }
        if matches!(b, b'[' | b']' | b'=') {
            push_span(spans, i, i + 1, p.punctuation, false, false);
            can_be_key = false;
            i += 1;
            continue;
        }

        // Bare key vs value literal (boolean, number, ISO date/time)
        let tok_start = i;
        while i < end
            && !bytes[i].is_ascii_whitespace()
            && !matches!(
                bytes[i],
                b'=' | b',' | b'[' | b']' | b'{' | b'}' | b'#' | b'"' | b'\''
            )
        {
            i = next_char_boundary(line, i);
        }
        let tok = &line[tok_start..i];
        let after = skip_ws(bytes, i);
        if can_be_key && after < end && bytes[after] == b'=' {
            push_span(spans, tok_start, i, p.key, false, false);
        } else if matches!(tok, "true" | "false") {
            push_span(spans, tok_start, i, p.boolean, false, true);
            can_be_key = false;
        } else {
            push_span(spans, tok_start, i, p.number, false, false);
            can_be_key = false;
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Shell / .env / Makefile / Dockerfile
// ---------------------------------------------------------------------------

const SHELL_KEYWORDS: &[&str] = &[
    "if",
    "then",
    "else",
    "elif",
    "fi",
    "for",
    "in",
    "do",
    "done",
    "while",
    "until",
    "case",
    "esac",
    "function",
    "return",
    "exit",
    "export",
    "local",
    "readonly",
    "declare",
    "typeset",
    "unset",
    "set",
    "shift",
    "source",
    "alias",
    "FROM",
    "RUN",
    "CMD",
    "ENTRYPOINT",
    "COPY",
    "ADD",
    "ENV",
    "ARG",
    "WORKDIR",
    "EXPOSE",
    "USER",
    "VOLUME",
    "LABEL",
];

fn tokenize_shell_env(line: &str, p: &SyntaxPalette, fg: Rgba, spans: &mut Vec<HighlightSpan>) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = skip_ws(bytes, 0);
    if i >= len {
        return;
    }
    if bytes[i] == b'#' {
        push_span(spans, i, len, p.comment, false, true);
        return;
    }

    // Optional leading `export ` before `KEY=value`
    if line[i..].starts_with("export ") || line[i..].starts_with("export\t") {
        push_span(spans, i, i + 6, p.keyword, false, false);
        i = skip_ws(bytes, i + 6);
    }

    // `KEY=value` assignment at start of command / `.env` line
    let ident_end = scan_ident_end(bytes, i);
    if ident_end > i && ident_end < len && bytes[ident_end] == b'=' {
        push_span(spans, i, ident_end, p.key, false, false);
        push_span(spans, ident_end, ident_end + 1, p.punctuation, false, false);
        i = ident_end + 1;
        // `.env` pure single-value check (`FOO=true`, `PORT=8080`)
        let code_end = find_inline_comment(line, i, true);
        let trimmed = line[i..code_end].trim();
        if !trimmed.is_empty() && !trimmed.contains(' ') && !trimmed.contains('\t') {
            if matches!(trimmed, "true" | "false" | "TRUE" | "FALSE") {
                let s = skip_ws(bytes, i);
                push_span(spans, s, s + trimmed.len(), p.boolean, false, true);
                if code_end < len {
                    push_span(spans, skip_ws(bytes, code_end), len, p.comment, false, true);
                }
                return;
            } else if is_yaml_number(trimmed) {
                let s = skip_ws(bytes, i);
                push_span(spans, s, s + trimmed.len(), p.number, false, false);
                if code_end < len {
                    push_span(spans, skip_ws(bytes, code_end), len, p.comment, false, true);
                }
                return;
            }
        }
    }

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            push_span(spans, i, len, p.comment, false, true);
            break;
        }
        if b == b'"' || b == b'\'' {
            i = scan_quoted_string(line, i, p.string, p.string, p.escape, spans);
            continue;
        }
        if b == b'$' {
            let mut e = i + 1;
            if e < len && (bytes[e] == b'{' || bytes[e] == b'(') {
                let close = if bytes[e] == b'{' { b'}' } else { b')' };
                e += 1;
                while e < len && bytes[e] != close {
                    e = next_char_boundary(line, e);
                }
                if e < len {
                    e += 1;
                }
            } else {
                while e < len
                    && (bytes[e].is_ascii_alphanumeric()
                        || matches!(bytes[e], b'_' | b'?' | b'!' | b'@' | b'*' | b'#'))
                {
                    e += 1;
                }
            }
            push_span(spans, i, e, p.func, false, false);
            i = e;
            continue;
        }
        if matches!(b, b'|' | b'&' | b';' | b'>' | b'<') {
            push_span(spans, i, i + 1, p.operator, false, false);
            i += 1;
            continue;
        }
        if b == b'-'
            && i + 1 < len
            && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'-')
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            let mut e = i + 1;
            while e < len && !bytes[e].is_ascii_whitespace() && bytes[e] != b'=' {
                e = next_char_boundary(line, e);
            }
            push_span(spans, i, e, p.key, false, false);
            i = e;
            continue;
        }
        let s = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && !matches!(
                bytes[i],
                b'"' | b'\'' | b'$' | b'|' | b'&' | b';' | b'>' | b'<'
            )
        {
            i = next_char_boundary(line, i);
        }
        let word = &line[s..i];
        if SHELL_KEYWORDS.contains(&word) {
            push_span(spans, s, i, p.keyword, false, false);
        } else {
            push_span(spans, s, i, fg, false, false);
        }
    }
}

// ---------------------------------------------------------------------------
// 6. Markdown (`*.md`)
// ---------------------------------------------------------------------------

fn tokenize_markdown(
    line: &str,
    state: LineState,
    p: &SyntaxPalette,
    fg: Rgba,
    spans: &mut Vec<HighlightSpan>,
) -> LineState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let ws = skip_ws(bytes, 0);
    if ws >= len {
        return state;
    }

    if line[ws..].starts_with("```") || line[ws..].starts_with("~~~") {
        push_span(spans, ws, len, p.comment, false, false);
        return if state == LineState::MarkdownCodeFence {
            LineState::Normal
        } else {
            LineState::MarkdownCodeFence
        };
    }

    if state == LineState::MarkdownCodeFence {
        push_span(spans, 0, len, p.string, false, false);
        return LineState::MarkdownCodeFence;
    }

    // Headings `# ...`
    if bytes[ws] == b'#' {
        let mut h = ws;
        while h < len && bytes[h] == b'#' {
            h += 1;
        }
        if h < len && bytes[h] == b' ' {
            push_span(spans, ws, len, p.func, true, false);
            return LineState::Normal;
        }
    }

    // Blockquote `> ...`
    if bytes[ws] == b'>' {
        push_span(spans, ws, len, p.comment, false, true);
        return LineState::Normal;
    }

    let mut i = ws;
    // List bullet `- `, `* `, `+ `
    if matches!(bytes[i], b'-' | b'*' | b'+') && i + 1 < len && bytes[i + 1] == b' ' {
        push_span(spans, i, i + 1, p.operator, false, false);
        i += 2;
    }

    while i < len {
        let b = bytes[i];
        if b == b'`' {
            if let Some(rel) = line[i + 1..].find('`') {
                let end = i + 1 + rel + 1;
                push_span(spans, i, end, p.string, false, false);
                i = end;
                continue;
            }
        }
        if b == b'*' && i + 1 < len && bytes[i + 1] == b'*' {
            if let Some(rel) = line[i + 2..].find("**") {
                let end = i + 2 + rel + 2;
                push_span(spans, i, end, p.type_name, true, false);
                i = end;
                continue;
            }
        }
        if b == b'[' {
            if let Some(close_b) = line[i + 1..].find(']') {
                let mid = i + 1 + close_b + 1;
                if mid < len && bytes[mid] == b'(' {
                    if let Some(close_p) = line[mid + 1..].find(')') {
                        let end = mid + 1 + close_p + 1;
                        push_span(spans, i, mid, p.key, false, false);
                        push_span(spans, mid, end, p.func, false, true);
                        i = end;
                        continue;
                    }
                }
            }
        }
        let next = next_char_boundary(line, i);
        push_span(spans, i, next, fg, false, false);
        i = next;
    }

    LineState::Normal
}

// ---------------------------------------------------------------------------
// 7. XML / HTML / SVG
// ---------------------------------------------------------------------------

fn tokenize_xml_html(
    line: &str,
    mut state: LineState,
    p: &SyntaxPalette,
    fg: Rgba,
    spans: &mut Vec<HighlightSpan>,
) -> LineState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    if state == LineState::HtmlComment {
        if let Some(rel) = line.find("-->") {
            let end = rel + 3;
            push_span(spans, 0, end, p.comment, false, true);
            state = LineState::Normal;
            i = end;
        } else {
            push_span(spans, 0, len, p.comment, false, true);
            return LineState::HtmlComment;
        }
    }

    while i < len {
        if line[i..].starts_with("<!--") {
            if let Some(rel) = line[i + 4..].find("-->") {
                let end = i + 4 + rel + 3;
                push_span(spans, i, end, p.comment, false, true);
                i = end;
                continue;
            } else {
                push_span(spans, i, len, p.comment, false, true);
                return LineState::HtmlComment;
            }
        }
        if bytes[i] == b'<' {
            let mut cur = i + 1;
            if cur < len && matches!(bytes[cur], b'/' | b'!' | b'?') {
                cur += 1;
            }
            push_span(spans, i, cur, p.punctuation, false, false);
            let name_start = cur;
            while cur < len
                && !bytes[cur].is_ascii_whitespace()
                && !matches!(bytes[cur], b'>' | b'/')
            {
                cur = next_char_boundary(line, cur);
            }
            push_span(spans, name_start, cur, p.boolean, false, false);

            while cur < len && bytes[cur] != b'>' {
                if bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                } else if bytes[cur] == b'"' || bytes[cur] == b'\'' {
                    cur = scan_quoted_string(line, cur, p.string, p.string, p.escape, spans);
                } else if matches!(bytes[cur], b'=' | b'/' | b'?') {
                    push_span(spans, cur, cur + 1, p.punctuation, false, false);
                    cur += 1;
                } else {
                    let a_start = cur;
                    while cur < len
                        && !bytes[cur].is_ascii_whitespace()
                        && !matches!(bytes[cur], b'=' | b'>' | b'/' | b'"' | b'\'')
                    {
                        cur = next_char_boundary(line, cur);
                    }
                    push_span(spans, a_start, cur, p.key, false, false);
                }
            }
            if cur < len && bytes[cur] == b'>' {
                push_span(spans, cur, cur + 1, p.punctuation, false, false);
                cur += 1;
            }
            i = cur;
            continue;
        }
        if bytes[i] == b'&' {
            if let Some(rel) = line[i + 1..].find(';') {
                if rel <= 12
                    && line[i + 1..i + 1 + rel]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'#')
                {
                    let end = i + 1 + rel + 1;
                    push_span(spans, i, end, p.escape, false, false);
                    i = end;
                    continue;
                }
            }
        }
        let s = i;
        while i < len && bytes[i] != b'<' && bytes[i] != b'&' {
            i = next_char_boundary(line, i);
        }
        push_span(spans, s, i, fg, false, false);
    }

    state
}

// ---------------------------------------------------------------------------
// 8. Compact Parameterized Code Scanner (Rust, Python, JS/TS, C/C++, Go, SQL)
// ---------------------------------------------------------------------------

struct CodeSpec {
    slash_comments: bool,
    hash_comments: bool,
    dash_comments: bool,
    case_insensitive_kw: bool,
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    constants: &'static [&'static str],
}

const RUST_SPEC: CodeSpec = CodeSpec {
    slash_comments: true,
    hash_comments: false,
    dash_comments: false,
    case_insensitive_kw: false,
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
        "pub", "ref", "return", "self", "static", "struct", "super", "trait", "type", "unsafe",
        "use", "where", "while",
    ],
    types: &[
        "Self", "String", "Vec", "Option", "Result", "Box", "Rc", "Arc", "bool", "char", "str",
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        "f32", "f64",
    ],
    constants: &["true", "false", "None", "Some", "Ok", "Err"],
};

const PYTHON_SPEC: CodeSpec = CodeSpec {
    slash_comments: false,
    hash_comments: true,
    dash_comments: false,
    case_insensitive_kw: false,
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
        "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is",
        "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with",
        "yield",
    ],
    types: &[
        "int", "float", "str", "bool", "list", "dict", "set", "tuple", "bytes", "object",
    ],
    constants: &["True", "False", "None", "self", "cls"],
};

const JS_SPEC: CodeSpec = CodeSpec {
    slash_comments: true,
    hash_comments: false,
    dash_comments: false,
    case_insensitive_kw: false,
    keywords: &[
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "default",
        "delete",
        "do",
        "else",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "if",
        "import",
        "in",
        "instanceof",
        "interface",
        "let",
        "new",
        "of",
        "return",
        "static",
        "switch",
        "throw",
        "try",
        "type",
        "typeof",
        "var",
        "void",
        "while",
        "yield",
    ],
    types: &[
        "Array", "Boolean", "Date", "Error", "Map", "Number", "Object", "Promise", "Record", "Set",
        "String", "any", "boolean", "never", "number", "string", "unknown",
    ],
    constants: &[
        "true",
        "false",
        "null",
        "undefined",
        "NaN",
        "Infinity",
        "this",
    ],
};

const C_SPEC: CodeSpec = CodeSpec {
    slash_comments: true,
    hash_comments: true,
    dash_comments: false,
    case_insensitive_kw: false,
    keywords: &[
        "auto",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "constexpr",
        "continue",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "explicit",
        "extern",
        "for",
        "goto",
        "if",
        "inline",
        "namespace",
        "new",
        "noexcept",
        "operator",
        "override",
        "private",
        "protected",
        "public",
        "return",
        "sizeof",
        "static",
        "struct",
        "switch",
        "template",
        "throw",
        "try",
        "typedef",
        "typename",
        "union",
        "using",
        "virtual",
        "volatile",
        "while",
    ],
    types: &[
        "bool", "char", "double", "float", "int", "long", "short", "signed", "size_t", "ssize_t",
        "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t", "int32_t", "int64_t",
        "unsigned", "void", "string", "vector",
    ],
    constants: &["true", "false", "NULL", "nullptr", "this"],
};

const GO_SPEC: CodeSpec = CodeSpec {
    slash_comments: true,
    hash_comments: false,
    dash_comments: false,
    case_insensitive_kw: false,
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "type",
        "var",
    ],
    types: &[
        "any",
        "bool",
        "byte",
        "comparable",
        "error",
        "float32",
        "float64",
        "int",
        "int8",
        "int16",
        "int32",
        "int64",
        "rune",
        "string",
        "uint",
        "uint8",
        "uint16",
        "uint32",
        "uint64",
        "uintptr",
    ],
    constants: &["true", "false", "nil", "iota"],
};

const SQL_SPEC: CodeSpec = CodeSpec {
    slash_comments: true,
    hash_comments: false,
    dash_comments: true,
    case_insensitive_kw: true,
    keywords: &[
        "SELECT",
        "FROM",
        "WHERE",
        "INSERT",
        "INTO",
        "VALUES",
        "UPDATE",
        "SET",
        "DELETE",
        "CREATE",
        "ALTER",
        "DROP",
        "TABLE",
        "INDEX",
        "VIEW",
        "JOIN",
        "INNER",
        "LEFT",
        "RIGHT",
        "OUTER",
        "ON",
        "AS",
        "AND",
        "OR",
        "NOT",
        "IN",
        "IS",
        "EXISTS",
        "GROUP",
        "BY",
        "ORDER",
        "ASC",
        "DESC",
        "HAVING",
        "LIMIT",
        "OFFSET",
        "UNION",
        "ALL",
        "DISTINCT",
        "CASE",
        "WHEN",
        "THEN",
        "ELSE",
        "END",
        "PRIMARY",
        "KEY",
        "FOREIGN",
        "REFERENCES",
        "DEFAULT",
        "BEGIN",
        "COMMIT",
        "ROLLBACK",
        "WITH",
        "RETURNING",
    ],
    types: &[
        "INT",
        "INTEGER",
        "BIGINT",
        "SMALLINT",
        "TEXT",
        "VARCHAR",
        "CHAR",
        "BOOLEAN",
        "BOOL",
        "FLOAT",
        "DOUBLE",
        "NUMERIC",
        "DECIMAL",
        "DATE",
        "TIMESTAMP",
        "JSON",
        "JSONB",
        "UUID",
        "BLOB",
        "SERIAL",
    ],
    constants: &["TRUE", "FALSE", "NULL"],
};

fn tokenize_code(
    line: &str,
    mut state: LineState,
    p: &SyntaxPalette,
    fg: Rgba,
    spec: &CodeSpec,
    spans: &mut Vec<HighlightSpan>,
) -> LineState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    if state == LineState::BlockComment {
        if let Some(rel) = line.find("*/") {
            let end = rel + 2;
            push_span(spans, 0, end, p.comment, false, true);
            state = LineState::Normal;
            i = end;
        } else {
            push_span(spans, 0, len, p.comment, false, true);
            return LineState::BlockComment;
        }
    } else if state == LineState::TripleDoubleQuote || state == LineState::TripleSingleQuote {
        let delim = if state == LineState::TripleDoubleQuote {
            "\"\"\""
        } else {
            "'''"
        };
        if let Some(rel) = line.find(delim) {
            let end = rel + 3;
            push_span(spans, 0, end, p.string, false, false);
            state = LineState::Normal;
            i = end;
        } else {
            push_span(spans, 0, len, p.string, false, false);
            return state;
        }
    }

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if spec.slash_comments && b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            push_span(spans, i, len, p.comment, false, true);
            break;
        }
        if spec.slash_comments && b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            if let Some(rel) = line[i + 2..].find("*/") {
                let end = i + 2 + rel + 2;
                push_span(spans, i, end, p.comment, false, true);
                i = end;
                continue;
            } else {
                push_span(spans, i, len, p.comment, false, true);
                return LineState::BlockComment;
            }
        }
        if spec.dash_comments && b == b'-' && i + 1 < len && bytes[i + 1] == b'-' {
            push_span(spans, i, len, p.comment, false, true);
            break;
        }
        if spec.hash_comments && b == b'#' {
            if spec.slash_comments {
                // C/C++ preprocessor `#include`
                let end = scan_ident_end(bytes, i + 1);
                push_span(spans, i, end, p.keyword, false, false);
                i = end;
                continue;
            } else {
                push_span(spans, i, len, p.comment, false, true);
                break;
            }
        }
        // Python triple-quoted strings
        if spec.hash_comments
            && !spec.slash_comments
            && i + 2 < len
            && (&line[i..i + 3] == "\"\"\"" || &line[i..i + 3] == "'''")
        {
            let is_dbl = b == b'"';
            let delim = if is_dbl { "\"\"\"" } else { "'''" };
            if let Some(rel) = line[i + 3..].find(delim) {
                let end = i + 3 + rel + 3;
                push_span(spans, i, end, p.string, false, false);
                i = end;
                continue;
            } else {
                push_span(spans, i, len, p.string, false, false);
                return if is_dbl {
                    LineState::TripleDoubleQuote
                } else {
                    LineState::TripleSingleQuote
                };
            }
        }
        // Strings (note: avoid treating Rust lifetimes `'a` as multi-token char strings)
        if b == b'"' || b == b'`' || b == b'\'' {
            if b == b'\'' && spec.slash_comments && !is_char_literal(bytes, i) {
                let end = scan_ident_end(bytes, i + 1);
                push_span(spans, i, end, p.key, false, false);
                i = end;
                continue;
            }
            i = scan_quoted_string(line, i, p.string, p.string, p.escape, spans);
            continue;
        }
        if b.is_ascii_digit() {
            let end = scan_number_end(bytes, i);
            push_span(spans, i, end, p.number, false, false);
            i = end;
            continue;
        }
        if b == b'@' && spec.hash_comments {
            let end = scan_ident_end(bytes, i + 1);
            push_span(spans, i, end, p.func, false, false);
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let end = scan_ident_end(bytes, i);
            let word = &line[i..end];
            let after = skip_ws(bytes, end);
            if match_word(spec.constants, word, spec.case_insensitive_kw) {
                push_span(spans, i, end, p.boolean, false, true);
            } else if match_word(spec.keywords, word, spec.case_insensitive_kw) {
                push_span(spans, i, end, p.keyword, false, false);
            } else if match_word(spec.types, word, spec.case_insensitive_kw)
                || (!spec.case_insensitive_kw && word.as_bytes()[0].is_ascii_uppercase())
            {
                push_span(spans, i, end, p.type_name, false, false);
            } else if after < len
                && (bytes[after] == b'('
                    || (bytes[after] == b'!' && after + 1 < len && bytes[after + 1] == b'('))
            {
                push_span(spans, i, end, p.func, false, false);
            } else {
                push_span(spans, i, end, fg, false, false);
            }
            i = end;
            continue;
        }
        if matches!(
            b,
            b'=' | b'+'
                | b'-'
                | b'*'
                | b'/'
                | b'%'
                | b'!'
                | b'<'
                | b'>'
                | b'&'
                | b'|'
                | b'^'
                | b'~'
                | b'?'
        ) {
            push_span(spans, i, i + 1, p.operator, false, false);
            i += 1;
            continue;
        }
        let next = next_char_boundary(line, i);
        push_span(spans, i, next, p.punctuation, false, false);
        i = next;
    }

    state
}

fn match_word(list: &[&str], word: &str, ci: bool) -> bool {
    if ci {
        list.iter().any(|w| w.eq_ignore_ascii_case(word))
    } else {
        list.contains(&word)
    }
}

fn is_char_literal(bytes: &[u8], start: usize) -> bool {
    let len = bytes.len();
    if start + 2 >= len {
        return false;
    }
    if bytes[start + 1] == b'\\' {
        bytes[(start + 2)..(start + 10).min(len)].contains(&b'\'')
    } else {
        // Single UTF-8 scalar followed immediately by `'`
        let mut j = start + 2;
        while j < len && (bytes[j] & 0xC0) == 0x80 {
            j += 1;
        }
        j < len && bytes[j] == b'\''
    }
}

// ---------------------------------------------------------------------------
// Low-level UTF-8-safe scanning helpers
// ---------------------------------------------------------------------------

#[inline]
fn next_char_boundary(s: &str, mut i: usize) -> usize {
    let bytes = s.as_bytes();
    let len = bytes.len();
    if i >= len {
        return len;
    }
    i += 1;
    while i < len && (bytes[i] & 0xC0) == 0x80 {
        i += 1;
    }
    i
}

#[inline]
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

#[inline]
fn trim_end_ws(bytes: &[u8], min: usize, mut end: usize) -> usize {
    while end > min && (bytes[end - 1] == b' ' || bytes[end - 1] == b'\t') {
        end -= 1;
    }
    end
}

#[inline]
fn count_visual_indent(bytes: &[u8]) -> usize {
    let mut col = 0usize;
    for &b in bytes {
        if b == b' ' {
            col += 1;
        } else if b == b'\t' {
            col += 2;
        } else {
            break;
        }
    }
    col
}

fn scan_ident_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    i
}

fn scan_number_end(bytes: &[u8], mut i: usize) -> usize {
    let len = bytes.len();
    if i < len && bytes[i] == b'-' {
        i += 1;
    }
    if i + 1 < len
        && bytes[i] == b'0'
        && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
    {
        i += 2;
        while i < len && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
            i += 1;
        }
        return i;
    }
    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }
    if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
        let save = i;
        i += 1;
        if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        if i < len && bytes[i].is_ascii_digit() {
            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
        } else {
            i = save;
        }
    }
    i
}

fn find_quoted_end(s: &str, start: usize) -> usize {
    find_quoted_end_With_quote(s, start, s.as_bytes()[start])
}

#[allow(non_snake_case)]
fn find_quoted_end_With_quote(s: &str, start: usize, quote: u8) -> usize {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = start + 1;
    while i < len {
        if bytes[i] == b'\\' && quote != b'\'' {
            i = next_char_boundary(s, i + 1);
            continue;
        }
        if bytes[i] == quote {
            if quote == b'\'' && i + 1 < len && bytes[i + 1] == b'\'' {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i = next_char_boundary(s, i);
    }
    len
}

fn scan_quoted_string(
    s: &str,
    start: usize,
    quote_color: Rgba,
    body_color: Rgba,
    escape_color: Rgba,
    spans: &mut Vec<HighlightSpan>,
) -> usize {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let quote = bytes[start];
    push_span(spans, start, start + 1, quote_color, false, false);
    let mut i = start + 1;
    let mut seg = i;

    while i < len {
        let b = bytes[i];
        if b == b'\\' && i + 1 < len {
            push_span(spans, seg, i, body_color, false, false);
            let mut esc_end = next_char_boundary(s, i + 1);
            if bytes[i + 1] == b'u' {
                let mut k = 0usize;
                while k < 4 && esc_end < len && bytes[esc_end].is_ascii_hexdigit() {
                    esc_end += 1;
                    k += 1;
                }
            }
            push_span(spans, i, esc_end, escape_color, false, false);
            i = esc_end;
            seg = i;
            continue;
        }
        if b == quote {
            push_span(spans, seg, i, body_color, false, false);
            push_span(spans, i, i + 1, quote_color, false, false);
            return i + 1;
        }
        i = next_char_boundary(s, i);
    }

    push_span(spans, seg, len, body_color, false, false);
    len
}

fn find_unquoted_byte(s: &str, start: usize, needle: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = start;
    while i < len {
        let b = bytes[i];
        if b == needle {
            return Some(i);
        }
        if b == b'"' || b == b'\'' {
            i = find_quoted_end_With_quote(s, i, b);
            continue;
        }
        i = next_char_boundary(s, i);
    }
    None
}

/// Locate the start of an inline comment (`#` or `;`) when preceded by whitespace outside quotes.
fn find_inline_comment(s: &str, start: usize, allow_semicolon: bool) -> usize {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = start;
    while i < len {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            i = find_quoted_end_With_quote(s, i, b);
            continue;
        }
        let is_comment_char = b == b'#' || (allow_semicolon && b == b';');
        if is_comment_char && i > start && (bytes[i - 1] == b' ' || bytes[i - 1] == b'\t') {
            if b == b'#' && is_hex_color_token(&s[i + 1..]) {
                i += 1;
                continue;
            }
            return i - 1;
        }
        i = next_char_boundary(s, i);
    }
    len
}

fn is_hex_color_token(after_hash: &str) -> bool {
    let tok_len = after_hash
        .bytes()
        .take_while(|b| !b.is_ascii_whitespace() && *b != b';' && *b != b',')
        .count();
    matches!(tok_len, 3 | 6 | 8)
        && after_hash.as_bytes()[..tok_len]
            .iter()
            .all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_config_sample_json_yaml_toml() {
        let mgr = SyntaxManager::new();
        let git_cfg = "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n";
        assert_eq!(
            mgr.detect_syntax(Some(Path::new("config.sample")), git_cfg),
            "INI / Config"
        );
        assert_eq!(
            mgr.detect_syntax(Some(Path::new("config")), git_cfg),
            "INI / Config"
        );
        assert_eq!(
            mgr.detect_syntax(Some(Path::new(".gitconfig")), ""),
            "INI / Config"
        );
        assert_eq!(
            mgr.detect_syntax(Some(Path::new("app.json.sample")), "{}"),
            "JSON"
        );
        assert_eq!(
            mgr.detect_syntax(Some(Path::new("settings.json")), "{\n  // comment\n}"),
            "JSON"
        );
        assert_eq!(
            mgr.detect_syntax(Some(Path::new("docker-compose.yml.example")), ""),
            "YAML"
        );
        assert_eq!(
            mgr.detect_syntax(Some(Path::new("config")), "apiVersion: v1\nkind: Config\n"),
            "YAML"
        );
        assert_eq!(mgr.detect_syntax(Some(Path::new("Cargo.toml")), ""), "TOML");
        assert_eq!(
            mgr.detect_syntax(Some(Path::new(".env.sample")), "PORT=8080"),
            "Shell / Env"
        );
    }

    #[test]
    fn test_mariana_ini_config_sample_matches_sublime_palette() {
        let mgr = SyntaxManager::new();
        let theme = UiTheme::dark_mariana();
        let lines = [
            "[core]",
            "\trepositoryformatversion = 0",
            "\tfilemode = true",
            "[remote \"origin\"]",
            "\turl = git@github.com:example/example-repo.git",
        ];
        let mut cache = SyntaxCache::new("INI / Config".into(), theme.syntax_theme_name.clone());

        let s0 = cache.highlight_line(0, |l| format!("{}\n", lines[l]), &mgr, theme.editor_fg);
        assert_eq!(s0[0].fg, theme.syntax.section);

        let s1 = cache
            .highlight_line(1, |l| format!("{}\n", lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(s1.iter().any(|sp| &lines[1][sp.start_byte..sp.end_byte]
            == "repositoryformatversion"
            && sp.fg == theme.syntax.key));
        assert!(
            s1.iter()
                .any(|sp| &lines[1][sp.start_byte..sp.end_byte] == "0"
                    && sp.fg == theme.syntax.string)
        );

        let s2 = cache
            .highlight_line(2, |l| format!("{}\n", lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(s2
            .iter()
            .any(|sp| &lines[2][sp.start_byte..sp.end_byte] == "filemode"
                && sp.fg == theme.syntax.key));
        assert!(s2
            .iter()
            .any(|sp| &lines[2][sp.start_byte..sp.end_byte] == "true"
                && sp.fg == theme.syntax.boolean
                && sp.italic));

        let s3 = cache
            .highlight_line(3, |l| format!("{}\n", lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(s3
            .iter()
            .any(|sp| &lines[3][sp.start_byte..sp.end_byte] == "origin"
                && sp.fg == theme.syntax.string));
    }

    #[test]
    fn test_jsonc_and_yaml_distinct_keys_values_booleans_numbers() {
        let mgr = SyntaxManager::new();
        let theme = UiTheme::dark_mariana();

        // JSONC
        let json_lines = [
            "{",
            "    // user comment",
            "    \"font_family\": \"monospace\",",
            "    \"font_size\": 14.0,",
            "    \"syntax_highlighting\": true",
            "}",
        ];
        let mut jcache = SyntaxCache::new("JSON".into(), theme.syntax_theme_name.clone());
        let jl1 = jcache
            .highlight_line(1, |l| format!("{}\n", json_lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(jl1
            .iter()
            .any(|sp| sp.fg == theme.syntax.comment && sp.italic));
        let jl2 = jcache
            .highlight_line(2, |l| format!("{}\n", json_lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(jl2
            .iter()
            .any(
                |sp| &json_lines[2][sp.start_byte..sp.end_byte] == "\"font_family\""
                    && sp.fg == theme.syntax.key
            ));
        assert!(jl2.iter().any(
            |sp| &json_lines[2][sp.start_byte..sp.end_byte] == "\"monospace\""
                && sp.fg == theme.syntax.string
        ));
        assert_ne!(theme.syntax.key, theme.syntax.string);
        let jl3 = jcache
            .highlight_line(3, |l| format!("{}\n", json_lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(jl3
            .iter()
            .any(|sp| &json_lines[3][sp.start_byte..sp.end_byte] == "14.0"
                && sp.fg == theme.syntax.number));
        let jl4 = jcache
            .highlight_line(4, |l| format!("{}\n", json_lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(jl4
            .iter()
            .any(|sp| &json_lines[4][sp.start_byte..sp.end_byte] == "true"
                && sp.fg == theme.syntax.boolean
                && sp.italic));

        // YAML
        let yaml_lines = [
            "server:",
            "  host: localhost",
            "  port: 8080",
            "  tls: false",
        ];
        let mut ycache = SyntaxCache::new("YAML".into(), theme.syntax_theme_name.clone());
        let yl1 = ycache
            .highlight_line(1, |l| format!("{}\n", yaml_lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(yl1
            .iter()
            .any(|sp| &yaml_lines[1][sp.start_byte..sp.end_byte] == "host"
                && sp.fg == theme.syntax.key));
        assert!(yl1.iter().any(
            |sp| &yaml_lines[1][sp.start_byte..sp.end_byte] == "localhost"
                && sp.fg == theme.syntax.string
        ));
        let yl2 = ycache
            .highlight_line(2, |l| format!("{}\n", yaml_lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(yl2
            .iter()
            .any(|sp| &yaml_lines[2][sp.start_byte..sp.end_byte] == "8080"
                && sp.fg == theme.syntax.number));
        let yl3 = ycache
            .highlight_line(3, |l| format!("{}\n", yaml_lines[l]), &mgr, theme.editor_fg)
            .to_vec();
        assert!(yl3
            .iter()
            .any(|sp| &yaml_lines[3][sp.start_byte..sp.end_byte] == "false"
                && sp.fg == theme.syntax.boolean
                && sp.italic));
    }
}
