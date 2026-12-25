use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::async_io::{finalize_loaded_payload, guard_panic, AsyncLoadKind};
use crate::config::{
    config_dir, create_private_dir, create_private_file, hot_exit_dir, session_path, Settings,
};
use crate::document::Document;
use crate::encoding::{EncodingId, LineEnding};
use crate::json_path::JsonPath;
use crate::selection::SelectionSet;
use crate::syntax::SyntaxManager;
use crate::workspace::ASYNC_LOAD_MIN_BYTES;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedTab {
    pub(crate) path: Option<JsonPath>,
    pub(crate) hot_exit_file: Option<JsonPath>,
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
    /// The user picked `encoding`, so the file isn't detected again when it is reopened.
    #[serde(default)]
    pub encoding_chosen: bool,
    #[serde(default)]
    pub mixed_line_endings: bool,
    /// The file had undecodable bytes, which the unsaved text shows as U+FFFD.
    #[serde(default)]
    pub decode_lossy: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionData {
    pub open_tabs: Vec<SavedTab>,
    pub active_tab: usize,
    pub(crate) recent_files: Vec<JsonPath>,
}

/// A backup of one document's unsaved text.
#[derive(Debug, Clone)]
struct Snapshot {
    /// Buffer version and file time the text belongs to.
    version: u64,
    disk_mtime: Option<SystemTime>,
    file: PathBuf,
    written: Instant,
}

/// How long a backup of a text this big may lag behind the editor, so that typing in a big file
/// doesn't write all of it every few seconds. Small texts are always written at once.
fn backup_interval(text_bytes: usize) -> Duration {
    const BYTES_PER_SECOND: usize = 2 * 1024 * 1024;
    const LONGEST: u64 = 60;
    Duration::from_secs(((text_bytes / BYTES_PER_SECOND) as u64).min(LONGEST))
}

/// Writes the session so that an interrupted or failed write never destroys the previous one:
/// new snapshots go to new files, `session.json` is replaced atomically, and only then are
/// unreferenced snapshots removed. Writing can run on a background thread (`prepare` + `run` +
/// `commit`); jobs never interleave and an older job never overwrites a newer one.
#[derive(Default)]
pub struct SessionWriter {
    /// By document id, so unchanged buffers aren't rewritten.
    snapshots: HashMap<u64, Snapshot>,
    saved_fingerprint: Option<u64>,
    failed: bool,
    next_seq: u64,
    next_job: u64,
    committed_job: u64,
    in_flight: Option<u64>,
    /// Some snapshots couldn't be restored: never delete files this session doesn't know.
    pub(crate) keep_unknown_snapshots: bool,
    /// Id of the newest job written to disk; locked for the whole write.
    disk: Arc<Mutex<u64>>,
}

/// A session snapshot ready to be written, possibly on another thread.
pub struct SessionJob {
    id: u64,
    disk: Arc<Mutex<u64>>,
    base_dir: PathBuf,
    /// Snapshot files to create, with the text to put in them.
    writes: Vec<(PathBuf, Rope)>,
    snapshots: HashMap<u64, Snapshot>,
    json: String,
    fingerprint: u64,
    keep_unknown_snapshots: bool,
}

#[derive(Debug)]
pub struct SessionJobResult {
    id: u64,
    /// A newer job had already been written, so this one wrote nothing.
    skipped: bool,
    result: io::Result<()>,
    snapshots: HashMap<u64, Snapshot>,
    fingerprint: u64,
}

impl SessionWriter {
    /// Whether tabs or buffer contents differ from what was last written. Cursor and scroll
    /// movement alone don't count; they are captured by the save on quit.
    pub fn has_changes(&self, documents: &[Document], active_tab: usize) -> bool {
        self.saved_fingerprint != Some(fingerprint(documents, active_tab, &self.lagging(documents)))
    }

    /// Big documents whose last backup is recent enough, with the version that backup holds.
    fn lagging(&self, documents: &[Document]) -> HashMap<u64, u64> {
        documents
            .iter()
            .filter_map(|doc| {
                let snap = self.snapshots.get(&doc.id)?;
                let lags = snap.version != doc.version
                    && doc.is_dirty()
                    // Not after a save or reload: the old text belongs to another file version
                    && snap.disk_mtime == doc.last_mtime
                    && snap.written.elapsed() < backup_interval(doc.buffer.len_bytes())
                    && snap.file.exists();
                lags.then_some((doc.id, snap.version))
            })
            .collect()
    }

    pub fn last_save_failed(&self) -> bool {
        self.failed
    }

    /// A background write has been started and not yet committed.
    pub fn is_in_flight(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Save open tabs, cursor/scroll positions, recent files, and unsaved/dirty snapshots
    /// (Hot Exit) under `base_dir`, on the calling thread.
    pub fn save(
        &mut self,
        base_dir: &Path,
        documents: &[Document],
        active_tab: usize,
        recent_files: &[PathBuf],
        hot_exit_enabled: bool,
    ) -> io::Result<()> {
        let job = self.prepare(
            base_dir,
            documents,
            active_tab,
            recent_files,
            hot_exit_enabled,
            &HashMap::new(),
        )?;
        self.commit(job.run())
    }

    /// Capture everything to write; text is snapshotted in $O(1)$ per buffer. Documents in
    /// `lagging` keep their last backup.
    fn prepare(
        &mut self,
        base_dir: &Path,
        documents: &[Document],
        active_tab: usize,
        recent_files: &[PathBuf],
        hot_exit_enabled: bool,
        lagging: &HashMap<u64, u64>,
    ) -> io::Result<SessionJob> {
        let dir = base_dir.join("hot_exit");
        let mut open_tabs = Vec::new();
        let mut snapshots = HashMap::new();
        let mut writes = Vec::new();
        // Not every tab is saved, so the active one may move
        let mut saved_active = 0;
        if hot_exit_enabled {
            for (idx, doc) in documents.iter().enumerate() {
                if idx == active_tab {
                    saved_active = open_tabs.len();
                }
                if doc.read_only && doc.file_path.is_none() {
                    continue; // Don't persist ephemeral reference tabs like Default Settings
                }
                let (line, col) = match doc.pending_goto {
                    // Still loading: keep the position it will jump to, not the empty placeholder's
                    Some((l, c)) if doc.loading.is_some() => {
                        (l.saturating_sub(1), c.unwrap_or(1).saturating_sub(1))
                    }
                    _ => doc.buffer.char_to_line_col(doc.selections.primary().head),
                };
                let mut hot_file = None;
                let should_snapshot =
                    doc.is_dirty() || (doc.file_path.is_none() && !doc.buffer.is_empty());
                if should_snapshot {
                    let snap = match self.snapshots.get(&doc.id) {
                        Some(snap)
                            if lagging.contains_key(&doc.id)
                                || (snap.version == doc.version && snap.file.exists()) =>
                        {
                            Snapshot {
                                disk_mtime: doc.last_mtime,
                                ..snap.clone()
                            }
                        }
                        _ => {
                            let file = self.new_snapshot_path(&dir);
                            writes.push((file.clone(), doc.buffer.rope().clone()));
                            Snapshot {
                                version: doc.version,
                                disk_mtime: doc.last_mtime,
                                file,
                                written: Instant::now(),
                            }
                        }
                    };
                    hot_file = Some(JsonPath(snap.file.clone()));
                    snapshots.insert(doc.id, snap);
                }
                if doc.file_path.is_some() || hot_file.is_some() {
                    open_tabs.push(SavedTab {
                        path: doc.file_path.clone().map(JsonPath),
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
                        encoding_chosen: doc.chosen_encoding.is_some(),
                        mixed_line_endings: doc.mixed_line_endings,
                        decode_lossy: doc.decode_lossy,
                    });
                }
            }
        }

        let data = SessionData {
            open_tabs,
            active_tab: saved_active,
            recent_files: recent_files.iter().cloned().map(JsonPath).collect(),
        };
        let json = match serde_json::to_string_pretty(&data) {
            Ok(j) => j,
            Err(e) => {
                self.failed = true;
                return Err(e.into());
            }
        };
        self.next_job += 1;
        Ok(SessionJob {
            id: self.next_job,
            disk: self.disk.clone(),
            base_dir: base_dir.to_path_buf(),
            writes,
            snapshots,
            json,
            fingerprint: fingerprint(documents, active_tab, lagging),
            keep_unknown_snapshots: self.keep_unknown_snapshots,
        })
    }

    /// Like `prepare`, for a regular backup that will run on another thread.
    pub fn prepare_background(
        &mut self,
        base_dir: &Path,
        documents: &[Document],
        active_tab: usize,
        recent_files: &[PathBuf],
        hot_exit_enabled: bool,
    ) -> io::Result<SessionJob> {
        let job = self.prepare(
            base_dir,
            documents,
            active_tab,
            recent_files,
            hot_exit_enabled,
            &self.lagging(documents),
        )?;
        self.in_flight = Some(job.id);
        Ok(job)
    }

    /// Record the outcome of a job. Outcomes older than one already recorded are ignored.
    pub fn commit(&mut self, r: SessionJobResult) -> io::Result<()> {
        if self.in_flight == Some(r.id) {
            self.in_flight = None;
        }
        if r.skipped || r.id <= self.committed_job {
            return Ok(());
        }
        self.committed_job = r.id;
        self.failed = r.result.is_err();
        if r.result.is_ok() {
            self.snapshots = r.snapshots;
            self.saved_fingerprint = Some(r.fingerprint);
        }
        r.result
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

impl SessionJob {
    /// Write the job to disk (blocking).
    pub fn run(self) -> SessionJobResult {
        let mut newest = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        let skipped = *newest > self.id;
        let result = if skipped {
            Ok(())
        } else {
            guard_panic(|| self.write()).unwrap_or_else(|msg| Err(io::Error::other(msg)))
        };
        if result.is_ok() && !skipped {
            *newest = self.id;
        }
        drop(newest);
        SessionJobResult {
            id: self.id,
            skipped,
            result,
            snapshots: self.snapshots,
            fingerprint: self.fingerprint,
        }
    }

    fn write(&self) -> io::Result<()> {
        let dir = self.base_dir.join("hot_exit");
        create_private_dir(&dir)?;
        for (path, rope) in &self.writes {
            write_atomic(path, |w| rope.write_to(w))?;
        }
        write_atomic(&self.base_dir.join("session.json"), |w| {
            w.write_all(self.json.as_bytes())
        })?;

        if self.keep_unknown_snapshots {
            return Ok(());
        }
        // The new session is committed; snapshots it doesn't reference are now stale
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if !self
                    .snapshots
                    .values()
                    .any(|s| s.file.file_name() == Some(name.as_os_str()))
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(())
    }
}

/// `lagging`: versions that count as backed up although the text has changed since.
fn fingerprint(documents: &[Document], active_tab: usize, lagging: &HashMap<u64, u64>) -> u64 {
    let mut h = DefaultHasher::new();
    active_tab.hash(&mut h);
    for d in documents {
        (
            d.id,
            lagging.get(&d.id).unwrap_or(&d.version),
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

fn write_atomic(
    path: &Path,
    fill: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = create_private_file(&tmp)
        .and_then(|f| {
            let mut w = BufWriter::new(f);
            fill(&mut w)?;
            w.into_inner().map_err(|e| e.into_error())?.sync_data()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// What `load_session` restored.
#[derive(Default)]
pub struct RestoredSession {
    pub documents: Vec<Document>,
    pub active_tab: usize,
    pub recent_files: Vec<PathBuf>,
    /// Ids of placeholder tabs whose file still has to be loaded in the background.
    pub deferred_loads: Vec<u64>,
    /// Something couldn't be restored; tell the user.
    pub warning: Option<String>,
    /// Backups that couldn't be restored are still in the Hot Exit directory: don't clean it up.
    pub keep_unknown_snapshots: bool,
}

/// `session.json` can't be used. Move it and the unsaved text it refers to out of the way, where
/// the next session write won't delete them.
fn set_aside_session(reason: &str) -> RestoredSession {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let dir = config_dir()
        .join("recovery")
        .join(format!("session_{stamp}"));
    let moved = create_private_dir(&dir).and_then(|()| {
        if let Ok(entries) = fs::read_dir(hot_exit_dir()) {
            for entry in entries {
                let entry = entry?;
                fs::rename(entry.path(), dir.join(entry.file_name()))?;
            }
        }
        fs::rename(session_path(), dir.join("session.json"))
    });
    let place = if moved.is_ok() { dir } else { hot_exit_dir() };
    let warning = format!(
        "Could not restore the last session ({reason}). Unsaved text was kept in {}",
        place.display()
    );
    eprintln!("subnotepad: {warning}");
    RestoredSession {
        warning: Some(warning),
        keep_unknown_snapshots: moved.is_err(),
        ..Default::default()
    }
}

/// Move a backup that can't be read out of the Hot Exit directory, where it would be deleted once
/// no session refers to it. Returns its new place, or `None` if it couldn't be moved.
fn set_aside_snapshot(snapshot: &Path) -> Option<PathBuf> {
    let dir = config_dir().join("recovery");
    create_private_dir(&dir).ok()?;
    let place = dir.join(snapshot.file_name()?);
    fs::rename(snapshot, &place).ok()?;
    Some(place)
}

/// Restore saved session tabs & recent files on startup. With `defer_large`, tabs for files of
/// at least `ASYNC_LOAD_MIN_BYTES` come back as empty placeholders listed in `deferred_loads`,
/// so startup never waits on reading them.
pub fn load_session(
    next_id: &mut u64,
    settings: &Settings,
    syntax_mgr: &SyntaxManager,
    theme_syntax_name: &str,
    defer_large: bool,
) -> RestoredSession {
    let raw = match fs::read(session_path()) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return RestoredSession::default(),
        Err(e) => return set_aside_session(&e.to_string()),
    };
    let data = match serde_json::from_slice::<SessionData>(&raw) {
        Ok(data) => data,
        Err(e) => return set_aside_session(&format!("session.json: {e}")),
    };

    let mut restored = RestoredSession {
        recent_files: data
            .recent_files
            .into_iter()
            .take(settings.recent_files_limit)
            .map(|p| p.0)
            .collect(),
        ..Default::default()
    };
    if !settings.hot_exit {
        // Switched off while the app was closed: the next session write would delete the backups
        set_aside_all(&data.open_tabs, &mut restored);
        return restored;
    }

    let mut missing = Vec::new();
    for (tab_idx, tab) in data.open_tabs.into_iter().enumerate() {
        if tab_idx == data.active_tab {
            restored.active_tab = restored.documents.len();
        }
        let id = *next_id;
        *next_id += 1;

        let snapshot = tab.hot_exit_file.as_ref().and_then(|snap| {
            let snap = &snap.0;
            fs::read_to_string(snap)
                .map_err(|e| {
                    if e.kind() == io::ErrorKind::NotFound {
                        restored.warning =
                            Some(format!("Unsaved text is missing: {}", snap.display()));
                        return;
                    }
                    let place = set_aside_snapshot(snap).unwrap_or_else(|| {
                        restored.keep_unknown_snapshots = true;
                        snap.clone()
                    });
                    let warning = format!(
                        "Could not restore unsaved text ({e}). Its backup is {}",
                        place.display()
                    );
                    eprintln!("subnotepad: {warning}");
                    restored.warning = Some(warning);
                })
                .ok()
        });
        let chosen_encoding = tab.encoding_chosen.then_some(tab.encoding);
        let mut doc = if let Some(content) = snapshot {
            // Unsaved text wins; the file on disk isn't read at all
            restore_snapshot(id, &tab, content, settings, syntax_mgr, theme_syntax_name)
        } else if let Some(JsonPath(ref p)) = tab.path {
            let p = p.clone();
            let size = match fs::metadata(&p) {
                Ok(m) if m.is_file() => m.len(),
                _ => {
                    missing.push(p);
                    continue;
                }
            };
            if defer_large && size >= ASYNC_LOAD_MIN_BYTES {
                let mut d = Document::new_untitled(id, settings, theme_syntax_name);
                d.file_path = Some(p);
                d.chosen_encoding = chosen_encoding;
                d.pending_goto = Some((tab.cursor_line + 1, Some(tab.cursor_col + 1)));
                restored.deferred_loads.push(id);
                d
            } else {
                match Document::open_with_encoding(
                    id,
                    p.clone(),
                    chosen_encoding,
                    settings,
                    syntax_mgr,
                    theme_syntax_name,
                ) {
                    Ok(d) => d,
                    Err(_) => {
                        missing.push(p);
                        continue;
                    }
                }
            }
        } else {
            continue;
        };

        if doc.pending_goto.is_none() {
            let pos = doc.buffer.line_col_to_char(tab.cursor_line, tab.cursor_col);
            doc.selections = SelectionSet::single(pos);
        }
        doc.scroll_y = tab.scroll_y;
        doc.pinned = tab.pinned;
        restored.documents.push(doc);
    }

    restored.active_tab = restored
        .active_tab
        .min(restored.documents.len().saturating_sub(1));
    if !missing.is_empty() {
        let names: Vec<_> = missing.iter().map(|p| p.display().to_string()).collect();
        let note = format!("Could not reopen {}", names.join(", "));
        restored.warning = Some(match restored.warning {
            Some(first) => format!("{first}. {note}"),
            None => note,
        });
    }
    restored
}

/// Move the unsaved text of `tabs` to the recovery directory and say where it is.
fn set_aside_all(tabs: &[SavedTab], restored: &mut RestoredSession) {
    let mut places = Vec::new();
    for JsonPath(snap) in tabs.iter().filter_map(|t| t.hot_exit_file.as_ref()) {
        if !snap.exists() {
            continue;
        }
        places.push(set_aside_snapshot(snap).unwrap_or_else(|| {
            restored.keep_unknown_snapshots = true;
            snap.clone()
        }));
    }
    let Some(dir) = places.first().and_then(|p| p.parent()) else {
        return;
    };
    let warning = format!(
        "\"hot_exit\" is off: unsaved text of {} tab(s) from the last session is in {}",
        places.len(),
        dir.display()
    );
    eprintln!("subnotepad: {warning}");
    restored.warning = Some(warning);
}

/// Rebuild a tab from its Hot Exit snapshot.
fn restore_snapshot(
    id: u64,
    tab: &SavedTab,
    content: String,
    settings: &Settings,
    syntax_mgr: &SyntaxManager,
    theme_syntax_name: &str,
) -> Document {
    let path = tab.path.as_ref().map(|p| p.0.clone());
    let meta = path.as_ref().and_then(|p| fs::metadata(p).ok());
    let mut doc = Document::new_untitled(id, settings, theme_syntax_name);
    doc.file_path = path.clone();
    let payload = finalize_loaded_payload(
        Rope::from_str(&content),
        tab.encoding,
        tab.line_ending,
        tab.mixed_line_endings,
        tab.decode_lossy,
        meta.as_ref().map_or(0, |m| m.len()),
        meta.and_then(|m| m.modified().ok()),
        settings.large_file_threshold_mb,
        settings.detect_indentation,
    );
    let syntax = if settings.syntax_highlighting && tab.syntax_name != "Plain Text" {
        tab.syntax_name.clone()
    } else {
        Document::initial_syntax(settings, syntax_mgr, path.as_deref(), &payload)
    };
    doc.apply_load(payload, AsyncLoadKind::InitialOpen, settings);
    doc.set_syntax(syntax, theme_syntax_name);
    doc.chosen_encoding = tab.encoding_chosen.then_some(tab.encoding);
    if tab.is_dirty || doc.file_path.is_none() {
        doc.history.mark_dirty_always();
        // `None`: there was no such file yet. If there is one now, saving asks first
        doc.last_mtime = tab.disk_mtime;
    }
    doc
}
