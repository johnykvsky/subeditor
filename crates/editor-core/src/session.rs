use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::buffer::TextBuffer;
use crate::config::{session_path, Settings};
use crate::document::Document;
use crate::encoding::{EncodingId, LineEnding};
use crate::selection::SelectionSet;
use crate::syntax::SyntaxManager;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedTab {
    pub path: Option<String>,
    pub hot_exit_file: Option<String>,
    pub encoding: EncodingId,
    pub line_ending: LineEnding,
    pub syntax_name: String,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub scroll_y: f32,
    pub is_dirty: bool,
    #[serde(default)]
    pub pinned: bool,
    /// File mtime the unsaved edits are based on, to detect outside changes made while closed.
    #[serde(default)]
    pub disk_mtime: Option<SystemTime>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionData {
    pub open_tabs: Vec<SavedTab>,
    pub active_tab: usize,
    pub recent_files: Vec<String>,
}

/// Writes the session so that an interrupted or failed write never destroys the previous one:
/// new snapshots go to new files, `session.json` is replaced atomically, and only then are
/// unreferenced snapshots removed.
#[derive(Default)]
pub struct SessionWriter {
    /// Document id -> (buffer version, snapshot file), so unchanged buffers aren't rewritten.
    snapshots: HashMap<u64, (u64, PathBuf)>,
    saved_fingerprint: Option<u64>,
    failed: bool,
    next_seq: u64,
}

impl SessionWriter {
    /// Whether tabs or buffer contents differ from what was last written. Cursor and scroll
    /// movement alone don't count; they are captured by the save on quit.
    pub fn has_changes(&self, documents: &[Document], active_tab: usize) -> bool {
        self.saved_fingerprint != Some(fingerprint(documents, active_tab))
    }

    pub fn last_save_failed(&self) -> bool {
        self.failed
    }

    /// Save open tabs, cursor/scroll positions, recent files, and unsaved/dirty snapshots
    /// (Hot Exit) under `base_dir`.
    pub fn save(
        &mut self,
        base_dir: &Path,
        documents: &[Document],
        active_tab: usize,
        recent_files: &[PathBuf],
        hot_exit_enabled: bool,
    ) -> io::Result<()> {
        let result = self.write(
            base_dir,
            documents,
            active_tab,
            recent_files,
            hot_exit_enabled,
        );
        self.failed = result.is_err();
        if result.is_ok() {
            self.saved_fingerprint = Some(fingerprint(documents, active_tab));
        }
        result
    }

    fn write(
        &mut self,
        base_dir: &Path,
        documents: &[Document],
        active_tab: usize,
        recent_files: &[PathBuf],
        hot_exit_enabled: bool,
    ) -> io::Result<()> {
        let dir = base_dir.join("hot_exit");
        fs::create_dir_all(&dir)?;

        let mut open_tabs = Vec::new();
        let mut snapshots = HashMap::new();
        if hot_exit_enabled {
            for doc in documents {
                if doc.read_only && doc.file_path.is_none() {
                    continue; // Don't persist ephemeral reference tabs like Default Settings
                }
                let (line, col) = doc.buffer.char_to_line_col(doc.selections.primary().head);
                let mut hot_file = None;
                let should_snapshot =
                    doc.is_dirty() || (doc.file_path.is_none() && !doc.buffer.is_empty());
                if should_snapshot {
                    let snap_path = match self.snapshots.get(&doc.id) {
                        Some((version, path)) if *version == doc.version && path.exists() => {
                            path.clone()
                        }
                        _ => {
                            let path = self.new_snapshot_path(&dir);
                            write_atomic(&path, doc.buffer.to_string_full().as_bytes())?;
                            path
                        }
                    };
                    hot_file = Some(snap_path.to_string_lossy().into_owned());
                    snapshots.insert(doc.id, (doc.version, snap_path));
                }
                if doc.file_path.is_some() || hot_file.is_some() {
                    open_tabs.push(SavedTab {
                        path: doc
                            .file_path
                            .as_ref()
                            .map(|p| p.to_string_lossy().into_owned()),
                        hot_exit_file: hot_file,
                        encoding: doc.encoding,
                        line_ending: doc.line_ending,
                        syntax_name: doc.syntax_name.clone(),
                        cursor_line: line,
                        cursor_col: col,
                        scroll_y: doc.scroll_y,
                        is_dirty: doc.is_dirty(),
                        pinned: doc.pinned,
                        disk_mtime: doc.last_mtime,
                    });
                }
            }
        }

        let data = SessionData {
            open_tabs,
            active_tab,
            recent_files: recent_files
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
        };
        let json = serde_json::to_string_pretty(&data)?;
        write_atomic(&base_dir.join("session.json"), json.as_bytes())?;
        self.snapshots = snapshots;

        // The new session is committed; snapshots it doesn't reference are now stale
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if !self
                    .snapshots
                    .values()
                    .any(|(_, p)| p.file_name() == Some(name.as_os_str()))
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(())
    }

    /// A file name no earlier run can have used, so existing snapshots are never overwritten.
    fn new_snapshot_path(&mut self, dir: &Path) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        self.next_seq += 1;
        dir.join(format!(
            "tab_{nanos}_{}_{}.txt",
            std::process::id(),
            self.next_seq
        ))
    }
}

fn fingerprint(documents: &[Document], active_tab: usize) -> u64 {
    let mut h = DefaultHasher::new();
    active_tab.hash(&mut h);
    for d in documents {
        (
            d.id,
            d.version,
            d.is_dirty(),
            d.pinned,
            &d.file_path,
            d.last_mtime,
        )
            .hash(&mut h);
        std::mem::discriminant(&d.encoding).hash(&mut h);
        std::mem::discriminant(&d.line_ending).hash(&mut h);
    }
    h.finish()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_data()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Restore saved session tabs & recent files on startup.
pub fn load_session(
    next_id: &mut u64,
    settings: &Settings,
    syntax_mgr: &SyntaxManager,
    theme_syntax_name: &str,
) -> (Vec<Document>, usize, Vec<PathBuf>) {
    let Ok(raw) = fs::read_to_string(session_path()) else {
        return (Vec::new(), 0, Vec::new());
    };
    let Ok(data) = serde_json::from_str::<SessionData>(&raw) else {
        return (Vec::new(), 0, Vec::new());
    };

    let recent_files: Vec<PathBuf> = data
        .recent_files
        .into_iter()
        .take(settings.recent_files_limit)
        .map(PathBuf::from)
        .collect();

    if !settings.hot_exit {
        return (Vec::new(), 0, recent_files);
    }

    let mut docs = Vec::new();
    for tab in data.open_tabs {
        let id = *next_id;
        *next_id += 1;

        let mut doc = if let Some(ref p_str) = tab.path {
            let p = PathBuf::from(p_str);
            if p.exists() {
                match Document::open_from_path(
                    id,
                    p.clone(),
                    settings,
                    syntax_mgr,
                    theme_syntax_name,
                ) {
                    Ok(d) => d,
                    // Keep the tab if it has unsaved text, even though the file can't be read
                    Err(_) if tab.hot_exit_file.is_some() => {
                        let mut d = Document::new_untitled(id, settings, theme_syntax_name);
                        d.file_path = Some(p);
                        d
                    }
                    Err(_) => continue,
                }
            } else if tab.hot_exit_file.is_some() {
                let mut d = Document::new_untitled(id, settings, theme_syntax_name);
                d.file_path = Some(p);
                d
            } else {
                continue;
            }
        } else {
            Document::new_untitled(id, settings, theme_syntax_name)
        };

        // Overlay unsaved Hot Exit buffer contents if present
        if let Some(ref snap) = tab.hot_exit_file {
            if let Ok(content) = fs::read_to_string(snap) {
                doc.buffer = TextBuffer::from_str(&content);
                doc.encoding = tab.encoding;
                doc.line_ending = tab.line_ending;
                let syn = if settings.syntax_highlighting {
                    if tab.syntax_name == "Plain Text" {
                        let head = doc
                            .buffer
                            .slice_to_string(0, doc.buffer.len_chars().min(2048));
                        syntax_mgr.detect_syntax(doc.file_path.as_deref(), &head)
                    } else {
                        tab.syntax_name.clone()
                    }
                } else {
                    "Plain Text".to_string()
                };
                doc.set_syntax(syn, theme_syntax_name);
                if tab.is_dirty || doc.file_path.is_none() {
                    doc.history.mark_dirty_always();
                    if tab.disk_mtime.is_some() {
                        doc.last_mtime = tab.disk_mtime;
                    }
                }
            }
        }

        let pos = doc.buffer.line_col_to_char(tab.cursor_line, tab.cursor_col);
        doc.selections = SelectionSet::single(pos);
        doc.scroll_y = tab.scroll_y;
        doc.pinned = tab.pinned;
        docs.push(doc);
    }

    let active = data.active_tab.min(docs.len().saturating_sub(1));
    (docs, active, recent_files)
}
