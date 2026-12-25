//! The window size, remembered between runs.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::{config_dir, create_private_dir, create_private_file};

/// Size without the frame, in logical pixels, and whether the window is maximized. The size is
/// the one it returns to when it no longer is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1180.0,
            height: 760.0,
            maximized: false,
        }
    }
}

fn file() -> PathBuf {
    config_dir().join("window.json")
}

impl WindowState {
    /// The remembered state, or the default when there is none or it makes no sense.
    pub fn load() -> Self {
        let usable = |s: &Self| {
            (200.0..=20_000.0).contains(&s.width) && (150.0..=20_000.0).contains(&s.height)
        };
        fs::read(file())
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .filter(usable)
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        create_private_dir(&config_dir())?;
        // Every window writes this file, so each needs a temp file of its own
        let tmp = config_dir().join(format!("window.json.{}.tmp", std::process::id()));
        let result = create_private_file(&tmp)
            .and_then(|mut f| f.write_all(&serde_json::to_vec(self)?))
            .and_then(|()| fs::rename(&tmp, file()));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}
