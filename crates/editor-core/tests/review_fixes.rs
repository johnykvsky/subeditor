//! Regression tests: session recovery, regex replacement in context, tab closing, encoding and
//! line ending detection, files deleted on disk, and settings written by the editor.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use editor_core::config::{config_dir, hot_exit_dir, session_path, user_settings_path};
use editor_core::test_support::isolate_config_dir;
use editor_core::{Command, EditorState, EncodingId, LineEnding, UiRequest};

/// The config directory is shared by the whole process.
fn isolated() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    isolate_config_dir();
    let _ = fs::remove_dir_all(config_dir());
    guard
}

fn window() -> EditorState {
    EditorState::new_with_options(&[], false)
}

fn temp_file(name: &str, content: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("subnotepad_rev_{}_{name}", std::process::id()));
    fs::write(&path, content).unwrap();
    path.canonicalize().unwrap()
}

fn change_outside(path: &Path, content: &[u8]) {
    fs::write(path, content).unwrap();
    let later = SystemTime::now() + Duration::from_secs(5);
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(later).unwrap();
}

fn text(state: &EditorState) -> String {
    state.active_doc().buffer.to_string_full()
}

#[test]
fn unreadable_session_keeps_unsaved_text_and_says_so() {
    let _guard = isolated();
    let mut state = EditorState::new(&[]);
    state.active_doc_mut().insert_text("precious", None);
    state.save_session().unwrap();
    fs::write(session_path(), "{ not a session").unwrap();

    let mut state = EditorState::new(&[]);
    let status = state.status_message.clone().unwrap_or_default();
    assert!(status.contains("Unsaved text was kept"), "{status}");
    state.active_doc_mut().insert_text("new text", None);
    state.save_session().unwrap();

    let kept: Vec<String> = fs::read_dir(config_dir().join("recovery"))
        .unwrap()
        .flat_map(|dir| fs::read_dir(dir.unwrap().path()).unwrap())
        .map(|file| fs::read_to_string(file.unwrap().path()).unwrap())
        .collect();
    assert!(kept.iter().any(|t| t == "precious"), "{kept:?}");
    assert_eq!(text(&EditorState::new(&[])), "new text");
}

#[cfg(unix)]
#[test]
fn backups_of_unsaved_text_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = isolated();
    fs::create_dir_all(hot_exit_dir()).unwrap();
    let mut state = EditorState::new(&[]);
    state.active_doc_mut().insert_text("secret", None);
    state.save_session().unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&hot_exit_dir()), 0o700);
    assert_eq!(mode(&session_path()), 0o600);
    for file in fs::read_dir(hot_exit_dir()).unwrap() {
        assert_eq!(mode(&file.unwrap().path()), 0o600);
    }
}

fn replace(input: &str, find: &str, with: &str, all: bool) -> String {
    let mut state = window();
    state.active_doc_mut().insert_text(input, None);
    state.active_doc_mut().go_to_line_col(1, None);
    state.find.visible = true;
    state.find.options.regex = true;
    state.find.find_input.set_text(find.into());
    state.find.replace_input.set_text(with.into());
    if all {
        state.replace_all();
    } else {
        state.replace_one(); // selects the match
        state.replace_one();
    }
    text(&state)
}

#[test]
fn regex_groups_are_expanded_when_the_match_depends_on_its_surroundings() {
    let _guard = isolated();
    let prices = "price=100 cost=200";
    let cases = [
        (prices, r"(?<==)(\d+)", "price=<100> cost=<200>"),
        ("foobar foobaz", r"(foo)(?=bar)", "<foo>bar foobaz"),
        ("ab b", r"\B(b)", "a<b> b"),
        ("foobar\nfoobar", r"^(foo)(?=bar)", "<foo>bar\n<foo>bar"),
    ];
    for (input, find, expected) in cases {
        assert_eq!(replace(input, find, "<$1>", true), expected, "{find}");
    }
    let one = replace(prices, r"(?<==)(\d+)", "<$1>", false);
    assert_eq!(one, "price=<100> cost=200");
}

#[test]
fn replacing_in_a_selection_expands_groups() {
    let _guard = isolated();
    let mut state = window();
    state
        .active_doc_mut()
        .insert_text("x=1\nx=2\nx=3\nx=4", None);
    state.active_doc_mut().selections =
        editor_core::SelectionSet::from_selection(editor_core::Selection::range(4, 11));
    state.open_find_panel(true);
    state.find.options.regex = true;
    state.find.find_input.set_text(r"(?<==)(\d)".into());
    state.find.replace_input.set_text("[$1]".into());
    state.replace_all();
    assert_eq!(text(&state), "x=1\nx=[2]\nx=[3]\nx=4");
}

#[test]
fn closing_another_tab_keeps_the_active_document() {
    let _guard = isolated();
    let mut state = window();
    for name in ["a", "b", "c"] {
        state.open_file(temp_file(name, name.as_bytes()));
    }
    state.select_tab(1);
    state.close_tab(0);
    assert_eq!(text(&state), "b");
    state.close_tab(1);
    assert_eq!(text(&state), "b");

    // The unsaved-changes prompt follows its document too
    state.open_file(temp_file("d", b"d"));
    state.active_doc_mut().insert_text("!", None);
    state.close_tab(1);
    state.force_close_tab(0);
    assert_eq!(state.confirm_close.as_ref().unwrap().tab_idx, 0);
}

#[test]
fn utf16_without_bom_survives_a_save() {
    let _guard = isolated();
    let units = || "hello\r\nworld\r\n".encode_utf16();
    let le: Vec<u8> = units().flat_map(u16::to_le_bytes).collect();
    let be: Vec<u8> = units().flat_map(u16::to_be_bytes).collect();
    for (bytes, encoding) in [(le, EncodingId::Utf16Le), (be, EncodingId::Utf16Be)] {
        let path = temp_file("utf16", &bytes);
        let mut state = window();
        state.open_file(path.clone());
        assert_eq!(state.active_doc().encoding, encoding);
        assert_eq!(text(&state), "hello\nworld\n");
        state.active_doc_mut().save(false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn mixed_line_endings_are_announced() {
    let _guard = isolated();
    let path = temp_file("mixed", b"a\r\nb\nc\r\n");
    let mut state = window();
    state.open_file(path.clone());
    let status = state.status_message.clone().unwrap();
    assert!(status.contains("mixed line endings"), "{status}");
    assert_ne!(state.active_doc().line_ending_label(), "CRLF");

    // Choosing the main style converts the others
    let doc = state.active_doc_mut();
    doc.set_line_ending(LineEnding::Crlf);
    assert!(doc.is_dirty());
    doc.save(false).unwrap();
    assert_eq!(doc.line_ending_label(), "CRLF");
    assert_eq!(fs::read(&path).unwrap(), b"a\r\nb\r\nc\r\n");
}

#[test]
fn a_chosen_encoding_survives_reloads_and_restarts() {
    let _guard = isolated();
    let path = temp_file("latin2", b"za\xbf\xf3\xb3\xe6\n");
    let mut state = EditorState::new(&[]);
    state.open_file(path.clone());
    assert_ne!(state.active_doc().encoding, EncodingId::Iso8859_2);
    state.reopen_active_with_encoding(EncodingId::Iso8859_2);

    change_outside(&path, b"za\xbf\xf3\xb3\xe6 again\n");
    assert!(state.check_external_modifications());
    assert_eq!(state.active_doc().encoding, EncodingId::Iso8859_2);
    assert!(text(&state).contains("again"));

    state.save_session().unwrap();
    let state = EditorState::new(&[]);
    assert_eq!(state.active_doc().encoding, EncodingId::Iso8859_2);
    assert!(text(&state).starts_with("zażół"));
}

#[test]
fn a_file_deleted_on_disk_is_reported_and_its_text_kept() {
    let _guard = isolated();
    let path = temp_file("deleted", b"only copy");
    let mut state = EditorState::new(&[]);
    state.open_file(path.clone());
    fs::remove_file(&path).unwrap();
    // Might be about to be recreated
    assert!(!state.check_external_modifications());
    assert!(!state.active_doc().is_dirty());
    std::thread::sleep(Duration::from_millis(1100));
    assert!(state.check_external_modifications());
    assert!(state.active_doc().is_dirty());
    assert!(state.status_message.as_ref().unwrap().contains("deleted"));
    assert!(!state.check_external_modifications(), "reported once");

    state.save_session().unwrap();
    assert_eq!(text(&EditorState::new(&[])), "only copy");

    // It came back: untouched text follows the file again
    change_outside(&path, b"restored");
    state.check_external_modifications();
    assert_eq!(text(&state), "restored");
    assert!(!state.active_doc().is_dirty());
}

#[test]
fn only_newlines_end_lines() {
    let _guard = isolated();
    let mut state = window();
    let doc = state.active_doc_mut();
    doc.insert_text("one\u{c}two\u{2028}x\u{85}y\nthree", None);
    assert_eq!(doc.buffer.len_lines(), 2);
    doc.move_lines_up();
    assert_eq!(text(&state), "three\none\u{c}two\u{2028}x\u{85}y");
}

#[test]
fn cut_removes_text_only_once_it_is_on_the_clipboard() {
    let _guard = isolated();
    let mut state = window();
    state.active_doc_mut().insert_text("text", None);
    state.active_doc_mut().select_all();
    let req = state.execute_command(Command::Cut);
    assert_eq!(req, UiRequest::CutToClipboard("text".into()));
    assert_eq!(text(&state), "text");
    state.finish_cut();
    assert_eq!(text(&state), "");
}

#[test]
fn a_picked_theme_is_remembered_without_resetting_other_options() {
    let _guard = isolated();
    let mut state = window();
    fs::write(
        user_settings_path(),
        "{\n    // my font\n    \"font_size\": 18.0\n}\n",
    )
    .unwrap();
    state.reload_config();
    state.execute_command(Command::ToggleLineNumbers);
    state.set_theme("Light (Clean)");
    // What the settings file watcher does next
    state.config_files_changed();
    assert!(!state.settings.show_line_numbers);

    let raw = fs::read_to_string(user_settings_path()).unwrap();
    assert!(raw.contains("// my font"), "{raw}");
    let state = window();
    assert_eq!(state.theme.name, "Light (Clean)");
    assert_eq!(state.settings.font_size, 18.0);
}
