//! Regression tests for ways unsaved or on-disk text could be lost.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use editor_core::test_support::{channel_sink, isolate_config_dir, pump_until};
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

/// An editor whose loads, saves and backups run in the background, with `path` open.
fn open_async(
    path: &Path,
) -> (
    EditorState,
    std::sync::mpsc::Receiver<editor_core::AsyncEvent>,
) {
    let (sink, rx) = channel_sink();
    let state = EditorState::new_with_sink(&[(path.to_path_buf(), None, None)], false, Some(sink));
    (state, rx)
}

/// A file big enough to be loaded on a background thread.
fn write_large_file(path: &Path) -> String {
    let text: String = (0..30_000).map(|i| format!("line {i:05}\n")).collect();
    assert!(text.len() as u64 >= editor_core::workspace::ASYNC_LOAD_MIN_BYTES);
    fs::write(path, &text).unwrap();
    text
}

#[test]
fn quit_waits_for_a_running_save_then_quits() {
    let _g = isolated();
    let path = temp_path("quit_wait.txt");
    fs::write(&path, "original").unwrap();
    let (mut state, rx) = open_async(&path);
    state.persists_session = false;
    state.active_doc_mut().insert_text("new ", None);

    assert_eq!(state.execute_command(Command::Save), UiRequest::None);
    assert!(state.any_save_in_flight());
    assert_eq!(state.execute_command(Command::Quit), UiRequest::None);

    pump_until(&mut state, &rx, |s| !s.any_save_in_flight());
    assert_eq!(state.take_ui_request(), Some(UiRequest::Quit));
    assert_eq!(fs::read_to_string(&path).unwrap(), "new original");
    let _ = fs::remove_file(&path);
}

#[test]
fn saving_from_the_close_prompt_closes_the_tab_once_written() {
    let _g = isolated();
    let path = temp_path("close_save.txt");
    fs::write(&path, "original").unwrap();
    let (mut state, rx) = open_async(&path);
    state.active_doc_mut().insert_text("new ", None);

    state.execute_command(Command::CloseTab);
    assert_eq!(
        state.resolve_confirm_close(ConfirmChoice::Save),
        UiRequest::None
    );
    let is_open = |s: &EditorState| s.documents.iter().any(|d| d.file_path.is_some());
    assert!(is_open(&state), "stays open until the save succeeds");

    pump_until(&mut state, &rx, |s| !is_open(s));
    assert_eq!(fs::read_to_string(&path).unwrap(), "new original");
    let _ = fs::remove_file(&path);
}

#[test]
fn save_as_is_refused_while_the_file_is_loading() {
    let _g = isolated();
    let path = temp_path("still_loading.txt");
    let target = temp_path("still_loading_copy.txt");
    let _ = fs::remove_file(&target);
    write_large_file(&path);
    let (sink, rx) = channel_sink();
    let mut state = EditorState::new_with_sink(&[], false, Some(sink));
    state.open_file(path.clone());
    assert!(state.active_doc().loading.is_some());

    state.finish_save_as(target.clone());
    assert!(
        !target.exists(),
        "the empty placeholder must not be written"
    );

    pump_until(&mut state, &rx, |s| s.active_doc().loading.is_none());
    let _ = fs::remove_file(&path);
}

#[test]
fn save_all_queues_behind_a_running_save() {
    let _g = isolated();
    let path = temp_path("save_all.txt");
    fs::write(&path, "original").unwrap();
    let (mut state, rx) = open_async(&path);
    state.active_doc_mut().insert_text("one ", None);
    state.execute_command(Command::Save);
    state.active_doc_mut().insert_text("two ", None);
    state.execute_command(Command::SaveAll);
    assert!(state.active_doc().save_queued);

    pump_until(&mut state, &rx, |s| !s.any_save_in_flight());
    assert_eq!(fs::read_to_string(&path).unwrap(), "one two original");
    assert!(!state.active_doc().is_dirty());
    let _ = fs::remove_file(&path);
}

#[test]
fn background_autosave_survives_a_crash() {
    let _g = isolated();
    let (sink, rx) = channel_sink();
    let mut state = EditorState::new_with_sink(&[], false, Some(sink));
    state
        .active_doc_mut()
        .insert_text("written off-thread", None);
    state.autosave_session();
    assert!(state.session_backup_in_flight());
    pump_until(&mut state, &rx, |s| !s.session_backup_in_flight());
    drop(state);

    let restored = EditorState::new_with_options(&[], true);
    assert_eq!(
        restored.active_doc().buffer.to_string_full(),
        "written off-thread"
    );
}

#[test]
fn large_restored_tabs_load_in_the_background() {
    let _g = isolated();
    let path = temp_path("large_restore.txt");
    let text = write_large_file(&path);
    let mut state = open(&path);
    state.active_doc_mut().go_to_line_col(101, Some(4));
    state.save_session().unwrap();
    drop(state);

    let (sink, rx) = channel_sink();
    let mut restored = EditorState::new_with_sink(&[], true, Some(sink));
    assert!(
        restored.active_doc().loading.is_some(),
        "startup doesn't wait"
    );

    pump_until(&mut restored, &rx, |s| s.active_doc().loading.is_none());
    let doc = restored.active_doc();
    assert_eq!(doc.buffer.to_string_full(), text);
    assert_eq!(
        doc.buffer.char_to_line_col(doc.selections.primary().head),
        (100, 3)
    );
    let _ = fs::remove_file(&path);
}

/// Set (or read) a `user.` extended attribute; `None` where the filesystem doesn't support them.
#[cfg(target_os = "linux")]
fn user_xattr(path: &Path, set: Option<&[u8]>) -> Option<Vec<u8>> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let name = CString::new("user.subnotepad_test").unwrap();
    // SAFETY: NUL-terminated strings and a live buffer of the given length
    unsafe {
        if let Some(v) = set {
            let rc = libc::setxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                v.as_ptr().cast(),
                v.len(),
                0,
            );
            return (rc == 0).then(|| v.to_vec());
        }
        let mut buf = vec![0u8; 256];
        let n = libc::getxattr(
            c_path.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        );
        (n >= 0).then(|| buf[..n as usize].to_vec())
    }
}

#[cfg(target_os = "linux")]
#[test]
fn saving_keeps_extended_attributes() {
    let _g = isolated();
    let path = temp_path("xattr.txt");
    fs::write(&path, "original").unwrap();
    if user_xattr(&path, Some(b"label")).is_none() {
        eprintln!("skipped: no user xattrs on this filesystem");
        let _ = fs::remove_file(&path);
        return;
    }
    let mut state = open(&path);
    state.active_doc_mut().insert_text("new ", None);
    state.active_doc_mut().save(false).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "new original");
    assert_eq!(user_xattr(&path, None).as_deref(), Some(&b"label"[..]));
    let _ = fs::remove_file(&path);
}

#[test]
fn saving_over_undecodable_bytes_asks_first() {
    let _g = isolated();
    let path = temp_path("undecodable.txt");
    // Valid Shift-JIS lead byte followed by an invalid trail byte
    fs::write(&path, b"ok \x81\x20 end").unwrap();
    let mut state = open(&path);
    let settings = state.settings.clone();
    state
        .active_doc_mut()
        .reopen_with_encoding(EncodingId::ShiftJis, &settings)
        .unwrap();
    assert!(state.active_doc().decode_lossy);
    state.active_doc_mut().insert_text("x", None);

    assert!(state.active_doc_mut().save(false).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"ok \x81\x20 end");
    // Repeating confirms; afterwards the file matches the text again
    state.active_doc_mut().save(false).unwrap();
    assert!(!state.active_doc().decode_lossy);
    let _ = fs::remove_file(&path);
}

#[test]
fn crash_backup_of_a_secondary_window_writes_recovery_files() {
    let _g = isolated();
    let mut state = EditorState::new_with_options(&[], false);
    state.persists_session = false;
    state.active_doc_mut().insert_text("rescue me", None);
    let files = state.emergency_backup().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(fs::read_to_string(&files[0]).unwrap(), "rescue me");
}

#[test]
fn external_changes_are_checked_off_the_ui_thread() {
    let _g = isolated();
    let path = temp_path("bg_check.txt");
    fs::write(&path, "before").unwrap();
    let (mut state, rx) = open_async(&path);
    pump_until(&mut state, &rx, |s| s.active_doc().loading.is_none());
    change_outside(&path, "after");

    // Only starts the check; a second call while it runs starts nothing more
    assert!(!state.check_external_modifications());
    assert!(!state.check_external_modifications());
    assert_eq!(state.active_doc().buffer.to_string_full(), "before");
    pump_until(&mut state, &rx, |s| {
        s.active_doc().buffer.to_string_full() == "after"
    });

    // With unsaved edits the tab is flagged instead of reloaded
    state.active_doc_mut().insert_text("mine ", None);
    change_outside(&path, "third");
    state.check_external_modifications();
    pump_until(&mut state, &rx, |s| s.active_doc().externally_modified);
    assert_eq!(state.active_doc().buffer.to_string_full(), "mine after");
    let _ = fs::remove_file(&path);
}
