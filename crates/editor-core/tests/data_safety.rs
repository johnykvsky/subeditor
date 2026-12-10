//! Regression tests for ways unsaved or on-disk text could be lost.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use editor_core::test_support::isolate_config_dir;
use editor_core::{config::config_dir, Command, ConfirmChoice, EditorState, EncodingId, UiRequest};

/// Point the config directory at a throwaway location and serialize tests, since they share it.
fn isolated() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    isolate_config_dir();
    assert!(config_dir().starts_with(std::env::temp_dir()));
    let _ = fs::remove_dir_all(config_dir());
    guard
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("subnotepad_safety_{}_{name}", std::process::id()))
}

fn open(path: &Path) -> EditorState {
    EditorState::new_with_options(&[(path.to_path_buf(), None, None)], false)
}

fn change_outside(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    // Force a distinct mtime regardless of filesystem timestamp granularity
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
}

#[test]
fn secondary_window_prompts_before_quitting_with_unsaved_text() {
    let _g = isolated();
    let mut state = EditorState::new_with_options(&[], false);
    state.persists_session = false;
    state.active_doc_mut().insert_text("unsaved", None);

    assert_eq!(state.execute_command(Command::Quit), UiRequest::None);
    assert!(state.confirm_close.is_some());
    assert_eq!(
        state.resolve_confirm_close(ConfirmChoice::DontSave),
        UiRequest::Quit
    );
}

#[test]
fn primary_window_with_hot_exit_quits_without_prompting() {
    let _g = isolated();
    let mut state = EditorState::new_with_options(&[], false);
    state.active_doc_mut().insert_text("unsaved", None);
    assert_eq!(state.execute_command(Command::Quit), UiRequest::Quit);
}

#[test]
fn autosave_survives_a_crash() {
    let _g = isolated();
    let mut state = EditorState::new_with_options(&[], false);
    state.active_doc_mut().insert_text("first", None);
    state.autosave_session();
    state.active_doc_mut().insert_text(" second", None);
    state.autosave_session();
    drop(state); // No quit path runs

    let restored = EditorState::new_with_options(&[], true);
    assert_eq!(
        restored.active_doc().buffer.to_string_full(),
        "first second"
    );
    assert!(restored.active_doc().is_dirty());
    assert_eq!(
        fs::read_dir(config_dir().join("hot_exit")).unwrap().count(),
        1
    );
}

#[test]
fn failed_session_write_keeps_the_previous_backup() {
    let _g = isolated();
    let mut state = EditorState::new_with_options(&[], false);
    state.active_doc_mut().insert_text("safe", None);
    state.save_session().unwrap();

    // A directory where the temp file belongs makes the next session.json write fail
    let blocker = config_dir().join("session.json.tmp");
    fs::create_dir(&blocker).unwrap();
    state.active_doc_mut().insert_text(" newer", None);
    assert!(state.save_session().is_err());
    assert!(!state.can_exit_without_prompt());

    let restored = EditorState::new_with_options(&[], true);
    assert_eq!(restored.active_doc().buffer.to_string_full(), "safe");

    fs::remove_dir(&blocker).unwrap();
    state.save_session().unwrap();
    assert!(state.can_exit_without_prompt());
}

#[test]
fn save_asks_before_overwriting_an_outside_change() {
    let _g = isolated();
    let path = temp_path("conflict.txt");
    fs::write(&path, "original").unwrap();
    let mut state = open(&path);
    state.active_doc_mut().insert_text("mine ", None);
    change_outside(&path, "theirs");

    state.execute_command(Command::Save);
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    assert!(state.active_doc().is_dirty());

    state.execute_command(Command::Save);
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine original");
    assert!(!state.active_doc().is_dirty());
    let _ = fs::remove_file(&path);
}

#[test]
fn outside_change_made_while_closed_is_detected_after_restore() {
    let _g = isolated();
    let path = temp_path("while_closed.txt");
    fs::write(&path, "original").unwrap();
    let mut state = open(&path);
    state.active_doc_mut().insert_text("mine ", None);
    state.save_session().unwrap();
    drop(state);
    change_outside(&path, "theirs");

    let mut restored = EditorState::new_with_options(&[], true);
    restored.execute_command(Command::Save);
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    let _ = fs::remove_file(&path);
}

#[cfg(unix)]
#[test]
fn blocking_save_replaces_the_file_atomically() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let _g = isolated();
    let path = temp_path("atomic.txt");
    fs::write(&path, "original").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let old_inode = fs::metadata(&path).unwrap().ino();

    let mut state = open(&path);
    state.active_doc_mut().insert_text("new ", None);
    state.active_doc_mut().save(false).unwrap();

    let meta = fs::metadata(&path).unwrap();
    assert_ne!(meta.ino(), old_inode, "written via rename, not in place");
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read_to_string(&path).unwrap(), "new original");
    let _ = fs::remove_file(&path);
}

#[test]
fn save_asks_before_losing_characters_the_encoding_lacks() {
    let _g = isolated();
    let path = temp_path("lossy.txt");
    fs::write(&path, "original").unwrap();
    let mut state = open(&path);
    state.active_doc_mut().insert_text("日本 ", None);
    let enc = EncodingId::Windows1252;

    // Refused: file and document encoding stay as they were
    let before = state.active_doc().encoding;
    assert!(state
        .active_doc_mut()
        .save_with_encoding(enc, false)
        .is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    assert_eq!(state.active_doc().encoding, before);
    assert!(state.active_doc().is_dirty());

    // An edit in between asks again
    state.active_doc_mut().insert_text("x", None);
    assert!(state
        .active_doc_mut()
        .save_with_encoding(enc, false)
        .is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");

    // Repeating confirms
    state
        .active_doc_mut()
        .save_with_encoding(enc, false)
        .unwrap();
    assert_ne!(fs::read_to_string(&path).unwrap(), "original");
    assert!(!state.active_doc().is_dirty());
    let _ = fs::remove_file(&path);
}

#[test]
fn closing_with_save_keeps_the_tab_when_characters_would_be_lost() {
    let _g = isolated();
    let path = temp_path("lossy_close.txt");
    fs::write(&path, "original").unwrap();
    let mut state = open(&path);
    state.active_doc_mut().encoding = EncodingId::Iso8859_1;
    state.active_doc_mut().insert_text("日本 ", None);

    state.execute_command(Command::CloseTab);
    state.resolve_confirm_close(ConfirmChoice::Save);
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    assert!(state.active_doc().is_dirty());
    assert!(state.active_doc().file_path.is_some());
    let _ = fs::remove_file(&path);
}
