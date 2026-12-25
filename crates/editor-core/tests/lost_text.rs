//! Ways to lose text around restarts, saving and undo, found in the December 2026 review.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use editor_core::config::{config_dir, user_settings_path};
use editor_core::test_support::isolate_config_dir;
use editor_core::window_state::WindowState;
use editor_core::{Command, EditorState, UiRequest};

/// An empty config directory and an empty folder for files; tests run one at a time.
fn isolated() -> (MutexGuard<'static, ()>, PathBuf) {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    isolate_config_dir();
    assert!(config_dir().starts_with(std::env::temp_dir()));
    let _ = fs::remove_dir_all(config_dir());
    let dir = config_dir().join("files");
    fs::create_dir_all(&dir).unwrap();
    (guard, dir.canonicalize().unwrap())
}

fn start() -> EditorState {
    EditorState::new_with_options(&[], true)
}

fn restart(mut state: EditorState) -> EditorState {
    state.save_session().unwrap();
    drop(state);
    start()
}

fn save(state: &mut EditorState) {
    assert_eq!(state.execute_command(Command::Save), UiRequest::None);
}

fn status(state: &EditorState) -> &str {
    state.status_message.as_deref().unwrap_or("")
}

fn text(state: &EditorState) -> String {
    state.active_doc().buffer.to_string_full()
}

fn paths(state: &EditorState) -> Vec<&Path> {
    state
        .documents
        .iter()
        .filter_map(|d| d.file_path.as_deref())
        .collect()
}

#[test]
fn the_warning_about_undecodable_bytes_survives_a_restart() {
    let (_g, dir) = isolated();
    let file = dir.join("bytes.txt");
    let original = b"\xef\xbb\xbfgood \xff\xfe bytes\n";
    fs::write(&file, original).unwrap();
    let mut state = start();
    state.open_file(file.clone());
    assert!(state.active_doc().decode_lossy);
    state.type_text("x");

    let mut state = restart(state);
    save(&mut state);
    assert_eq!(fs::read(&file).unwrap(), original, "{}", status(&state));
    save(&mut state);
    assert_ne!(fs::read(&file).unwrap(), original);
}

#[test]
fn a_file_created_while_closed_is_not_overwritten_without_asking() {
    let (_g, dir) = isolated();
    let file = dir.join("new.txt");
    let mut state = start();
    assert!(state.open_cli_target(file.clone(), None, None));
    state.type_text("mine");

    let mut state = {
        state.save_session().unwrap();
        fs::write(&file, "theirs").unwrap();
        start()
    };
    save(&mut state);
    assert_eq!(fs::read_to_string(&file).unwrap(), "theirs");
    save(&mut state);
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
}

#[cfg(target_os = "linux")]
#[test]
fn file_names_that_are_not_utf8_survive_a_restart() {
    use std::os::unix::ffi::OsStrExt;
    let (_g, dir) = isolated();
    let file = dir.join(std::ffi::OsStr::from_bytes(b"za\xbf.txt"));
    fs::write(&file, "old").unwrap();
    let mut state = start();
    state.open_file(file.clone());
    assert_eq!(state.active_doc().display_title(), "za\u{FFFD}.txt");
    state.type_text("new ");

    let mut state = restart(state);
    assert_eq!(paths(&state), [&file]);
    assert_eq!(state.recent_files, std::slice::from_ref(&file));
    save(&mut state);
    assert_eq!(fs::read_to_string(&file).unwrap(), "new old");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_read_only_file_is_replaced_only_after_asking() {
    let (_g, dir) = isolated();
    let file = dir.join("protected.txt");
    fs::write(&file, "old").unwrap();
    let mut permissions = fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions).unwrap();
    let mut state = start();
    state.open_file(file.clone());
    state.type_text("new ");

    save(&mut state);
    assert!(status(&state).contains("read-only"), "{}", status(&state));
    assert_eq!(fs::read_to_string(&file).unwrap(), "old");
    save(&mut state);
    assert_eq!(fs::read_to_string(&file).unwrap(), "new old");
    assert!(fs::metadata(&file).unwrap().permissions().readonly());
}

#[test]
fn switching_hot_exit_off_while_closed_keeps_the_unsaved_text() {
    let (_g, _dir) = isolated();
    let mut state = start();
    state.type_text("not saved anywhere");
    state.save_session().unwrap();
    drop(state);
    fs::write(user_settings_path(), r#"{"hot_exit": false}"#).unwrap();

    let mut state = start();
    assert!(status(&state).contains("recovery"), "{}", status(&state));
    state.save_session().unwrap();
    let kept: Vec<String> = fs::read_dir(config_dir().join("recovery"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    assert_eq!(kept, ["not saved anywhere"]);
}

#[test]
fn a_replaced_carriage_return_is_one_line_break() {
    let (_g, dir) = isolated();
    let file = dir.join("dos.txt");
    fs::write(&file, "a;b;c\r\n").unwrap();
    let mut state = start();
    state.open_file(file.clone());
    state.open_find_panel(true);
    state.find.options.regex = true;
    state.find.find_input.set_text(";".into());
    state.find.replace_input.set_text(r"\r\n".into());
    state.replace_all();
    save(&mut state);
    assert_eq!(fs::read_to_string(&file).unwrap(), "a\r\nb\r\nc\r\n");
}

#[test]
fn find_next_moves_on_from_an_empty_match() {
    let (_g, _dir) = isolated();
    let mut state = start();
    state.type_text("a\nb\nc");
    state.active_doc_mut().go_to_line_col(1, None);
    state.open_find_panel(false);
    state.find.options.regex = true;
    state.find.find_input.set_text("^".into());
    let mut found = Vec::new();
    for _ in 0..4 {
        state.find_next();
        found.push(state.active_doc().selections.primary().head);
    }
    assert_eq!(found, [2, 4, 0, 2]);
}

#[test]
fn replacing_line_ends_one_by_one_reaches_every_line() {
    let (_g, _dir) = isolated();
    let mut state = start();
    state.type_text("a\nb\nc");
    state.active_doc_mut().go_to_line_col(1, Some(2));
    state.open_find_panel(true);
    state.find.options.regex = true;
    state.find.find_input.set_text("$".into());
    state.find.replace_input.set_text(";".into());
    for _ in 0..3 {
        state.replace_one();
    }
    assert_eq!(text(&state), "a;\nb;\nc;");
}

#[test]
fn the_same_tab_is_active_after_a_restart() {
    let (_g, dir) = isolated();
    let files = ["a", "b", "c"].map(|n| dir.join(n));
    let mut state = start();
    for f in &files {
        fs::write(f, "x").unwrap();
        state.open_file(f.clone());
    }
    // An empty tab before the active one isn't saved
    state.new_tab();
    state.move_tab(3, 0);
    state.select_tab(2);
    assert_eq!(state.active_doc().file_path.as_ref(), Some(&files[1]));

    let state = restart(state);
    assert_eq!(state.active_doc().file_path.as_ref(), Some(&files[1]));

    // A tab before it whose file is gone is reported
    fs::remove_file(&files[0]).unwrap();
    let state = start();
    assert_eq!(paths(&state), [&files[1], &files[2]]);
    assert_eq!(state.active_doc().file_path.as_ref(), Some(&files[1]));
    let gone = files[0].display().to_string();
    assert!(status(&state).contains(&gone), "{}", status(&state));
}

#[cfg(unix)]
#[test]
fn a_named_pipe_is_refused_instead_of_waited_for() {
    let (_g, dir) = isolated();
    let pipe = dir.join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let (sender, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut state = start();
        state.open_file(pipe);
        sender.send(status(&state).to_string()).unwrap();
    });
    let status = done
        .recv_timeout(Duration::from_secs(20))
        .expect("opening the pipe hangs");
    assert!(status.contains("pipe"), "{status}");
}

#[cfg(unix)]
#[test]
fn saving_through_symlinks_keeps_them_and_opens_one_tab() {
    let (_g, dir) = isolated();
    let real = dir.join("real");
    let link = dir.join("link");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let mut state = start();
    state.type_text("text");
    state.finish_save_as(link.join("new.txt"));
    state.open_file(link.join("new.txt"));
    state.open_file(real.join("new.txt"));
    assert_eq!(paths(&state), [real.join("new.txt")]);

    // A new file named on the command line
    assert!(state.open_cli_target(link.join("cli.txt"), None, None));
    save(&mut state);
    state.open_file(real.join("cli.txt"));
    assert_eq!(state.documents.len(), 2);
}

#[cfg(unix)]
#[test]
fn settings_behind_a_symlink_apply_when_saved() {
    let (_g, dir) = isolated();
    let real = dir.join("settings.json");
    fs::write(&real, r#"{"tab_size": 4}"#).unwrap();
    std::os::unix::fs::symlink(&real, user_settings_path()).unwrap();
    let mut state = start();
    state.open_file(user_settings_path());
    state.execute_command(Command::SelectAll);
    state.type_text(r#"{"tab_size": 7}"#);
    save(&mut state);
    assert_eq!(state.settings.tab_size, 7, "{}", status(&state));

    state.set_theme("Auto");
    assert!(fs::symlink_metadata(user_settings_path())
        .unwrap()
        .is_symlink());
    assert!(fs::read_to_string(&real).unwrap().contains("Auto"));
}

#[test]
fn a_dialog_saves_the_tab_it_was_opened_for() {
    let (_g, dir) = isolated();
    let mut state = start();
    state.type_text("first");
    let first = state.active_doc().id;
    state.new_tab();
    state.type_text("second");
    state.finish_save_as_for(first, dir.join("first.txt"));
    assert_eq!(fs::read_to_string(dir.join("first.txt")).unwrap(), "first");
    assert_eq!(text(&state), "second");

    // Closed while the dialog was open
    state.force_close_tab(0);
    state.finish_save_as_for(first, dir.join("other.txt"));
    assert!(!dir.join("other.txt").exists());
}

fn backups() -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(config_dir().join("hot_exit"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    all.sort_by_key(String::len);
    all
}

#[test]
fn a_big_text_is_backed_up_less_often_but_never_forgotten() {
    let (_g, dir) = isolated();
    // Backed up at most every 10 s or so
    let big = "0123456789abcde\n".repeat(20 * 1024 * 1024 / 16);
    let file = dir.join("big.txt");
    fs::write(&file, &big).unwrap();
    let mut state = start();
    state.open_file(file.clone());
    state.type_text("1");
    state.autosave_session();
    assert_eq!(backups()[0].len(), big.len() + 1);

    // The next change waits, while a small text beside it doesn't
    state.type_text("2");
    state.new_tab();
    state.type_text("small");
    state.autosave_session();
    let saved = backups();
    assert_eq!(saved[0], "small");
    assert_eq!(saved[1].len(), big.len() + 1);

    // Quitting writes everything
    let mut state = restart(state);
    state.select_tab(0);
    assert_eq!(state.active_doc().buffer.len_bytes(), big.len() + 2);

    // Text dropped by a reload isn't kept as a backup of the new file version
    state.type_text("3");
    state.autosave_session();
    fs::write(&file, format!("disk {big}")).unwrap();
    File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    state.execute_command(Command::ReloadFromDisk);
    state.type_text("4");
    state.autosave_session();
    assert_eq!(backups()[1].len(), big.len() + "disk 4".len());
}

#[test]
fn the_auto_theme_follows_the_desktop() {
    let (_g, _dir) = isolated();
    let mut state = start();
    state.set_system_dark(Some(false));
    assert_eq!(state.theme.name, "Dark (Mariana)", "not asked to follow");

    state.set_theme("Auto");
    assert_eq!(state.theme.name, "Light (Clean)");
    state.set_system_dark(Some(true));
    assert_eq!(state.theme.name, "Dark (Mariana)");
    assert_eq!(state.theme_choice(), "Auto");

    let mut state = start();
    assert!(state.follows_system_theme());
    state.set_system_dark(Some(false));
    assert_eq!(state.theme.name, "Light (Clean)");
    state.config_files_changed();
    assert_eq!(state.theme.name, "Light (Clean)");
    state.set_theme("Dark (Monokai)");
    assert_eq!(state.theme_choice(), "Dark (Monokai)");
}

#[test]
fn the_window_size_is_remembered() {
    let (_g, _dir) = isolated();
    assert_eq!(WindowState::load(), WindowState::default());
    let state = WindowState {
        width: 900.0,
        height: 600.5,
        maximized: true,
    };
    state.save().unwrap();
    assert_eq!(WindowState::load(), state);

    let file = config_dir().join("window.json");
    for bad in ["{", r#"{"width":0,"height":600,"maximized":false}"#] {
        fs::write(&file, bad).unwrap();
        assert_eq!(WindowState::load(), WindowState::default());
    }
}
