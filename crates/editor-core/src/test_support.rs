//! Helpers shared by tests across both crates.

use std::sync::Once;

/// Point the config directory at a throwaway location, so tests never read or write the
/// developer's real settings and session. Call before creating an `EditorState`.
pub fn isolate_config_dir() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let dir =
            std::env::temp_dir().join(format!("subnotepad_test_config_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("SUBNOTEPAD_CONFIG_DIR", dir);
    });
}
