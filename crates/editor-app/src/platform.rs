//! Small OS-specific behaviours for the app shell.
//!
//! Everything here compiles on every platform; OS differences are selected with
//! `MACOS` so the same code paths stay compiled and testable everywhere.

use std::path::Path;

use winit::keyboard::{Key, ModifiersState, NamedKey};

/// True on macOS, where Cmd (not Ctrl) is the command modifier and Option+arrows
/// move by word like in other native text views.
pub const MACOS: bool = cfg!(target_os = "macos");

/// Whether the primary command modifier (Cmd on macOS, Ctrl elsewhere) is held.
pub fn is_primary_modifier(mods: ModifiersState) -> bool {
    is_primary_modifier_on(MACOS, mods, None)
}

/// Like [`is_primary_modifier`], for a key press. On macOS the physical Ctrl key also counts
/// for Tab, because Cmd+Tab belongs to the system app switcher and Ctrl+Tab is the native
/// way to cycle tabs.
pub fn is_primary_modifier_for_key(mods: ModifiersState, key: &Key) -> bool {
    is_primary_modifier_on(MACOS, mods, Some(key))
}

fn is_primary_modifier_on(macos: bool, mods: ModifiersState, key: Option<&Key>) -> bool {
    if macos {
        mods.super_key() || (mods.control_key() && matches!(key, Some(Key::Named(NamedKey::Tab))))
    } else {
        mods.control_key() || mods.super_key()
    }
}

/// The text a key press types into the buffer, if any. Shortcut chords type nothing, and
/// neither do control characters. On macOS Option is a text modifier (Option+a gives `ą` on
/// a Polish layout, Option+L gives `@` on a German one), so only Cmd and Ctrl block text.
pub fn typed_text(mods: ModifiersState, text: Option<&str>) -> Option<&str> {
    typed_text_on(MACOS, mods, text)
}

fn typed_text_on(macos: bool, mods: ModifiersState, text: Option<&str>) -> Option<&str> {
    let blocked = mods.control_key() || mods.super_key() || (!macos && mods.alt_key());
    text.filter(|t| !blocked && !t.is_empty() && !t.chars().any(char::is_control))
}

/// On macOS, Option+key that types a character is text input, not a shortcut: a binding like
/// `alt+z` would otherwise swallow `ż` on a Polish layout. Shortcuts that also hold Cmd, and
/// Option with keys that type nothing (F3, Enter, arrows, dead keys), still go to the keymap.
pub fn option_types_text(mods: ModifiersState, key: &Key, typed: Option<&str>) -> bool {
    MACOS && mods.alt_key() && matches!(key, Key::Character(_)) && typed.is_some()
}

/// Open `dir` in the platform file manager (`open` on macOS, `xdg-open` elsewhere).
pub fn open_in_file_manager(dir: &Path) {
    let opener = if MACOS { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(opener).arg(dir).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, sup: bool, alt: bool) -> ModifiersState {
        let mut m = ModifiersState::empty();
        m.set(ModifiersState::CONTROL, ctrl);
        m.set(ModifiersState::SUPER, sup);
        m.set(ModifiersState::ALT, alt);
        m
    }

    #[test]
    fn test_option_types_text_on_macos_only() {
        let opt = mods(false, false, true);
        assert_eq!(typed_text_on(true, opt, Some("ą")), Some("ą"));
        assert_eq!(typed_text_on(false, opt, Some("ą")), None);
        // Cmd / Ctrl chords never type, nor do control characters (physical Ctrl+A on macOS)
        assert_eq!(
            typed_text_on(true, mods(false, true, false), Some("s")),
            None
        );
        assert_eq!(
            typed_text_on(true, mods(true, false, false), Some("\u{1}")),
            None
        );
        assert_eq!(
            typed_text_on(true, mods(false, false, false), Some("\u{1}")),
            None
        );
        assert_eq!(
            typed_text_on(false, mods(false, false, false), Some("a")),
            Some("a")
        );
    }

    #[test]
    fn test_ctrl_tab_is_primary_on_macos() {
        let tab = Key::Named(NamedKey::Tab);
        let ctrl = mods(true, false, false);
        assert!(is_primary_modifier_on(true, ctrl, Some(&tab)));
        assert!(!is_primary_modifier_on(true, ctrl, None));
        assert!(!is_primary_modifier_on(
            true,
            ctrl,
            Some(&Key::Character("s".into()))
        ));
        assert!(is_primary_modifier_on(true, mods(false, true, false), None));
        assert!(is_primary_modifier_on(false, ctrl, None));
    }
}
