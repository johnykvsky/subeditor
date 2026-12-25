//! Small desktop-specific behaviours for the app shell.

use std::path::Path;

use winit::keyboard::ModifiersState;

/// Whether the primary command modifier (Ctrl, or Super) is held.
pub fn is_primary_modifier(mods: ModifiersState) -> bool {
    mods.control_key() || mods.super_key()
}

/// The text a key press types into the buffer, if any. Shortcut chords type nothing, and
/// neither do control characters.
pub fn typed_text(mods: ModifiersState, text: Option<&str>) -> Option<&str> {
    let blocked = mods.control_key() || mods.super_key() || mods.alt_key();
    text.filter(|t| !blocked && !t.is_empty() && !t.chars().any(char::is_control))
}

/// Open `dir` in the file manager.
pub fn open_in_file_manager(dir: &Path) {
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shortcuts_and_control_characters_type_nothing() {
        let none = ModifiersState::empty();
        assert_eq!(typed_text(none, Some("a")), Some("a"));
        assert_eq!(typed_text(none, Some("\u{1}")), None);
        assert_eq!(typed_text(none, None), None);
        assert_eq!(typed_text(ModifiersState::SHIFT, Some("A")), Some("A"));
        for held in [
            ModifiersState::ALT,
            ModifiersState::CONTROL,
            ModifiersState::SUPER,
        ] {
            assert_eq!(typed_text(held, Some("s")), None);
        }
    }

    #[test]
    fn test_ctrl_and_super_are_primary() {
        assert!(is_primary_modifier(ModifiersState::CONTROL));
        assert!(is_primary_modifier(ModifiersState::SUPER));
        assert!(!is_primary_modifier(ModifiersState::ALT));
        assert!(!is_primary_modifier(ModifiersState::empty()));
    }
}
