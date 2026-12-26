//! Regression tests: session recovery, regex replacement in context, tab closing, encoding and
//! line ending detection, files deleted on disk, and settings written by the editor.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use editor_core::config::{config_dir, hot_exit_dir, session_path, user_settings_path};
use editor_core::test_support::channel_sink;
use editor_core::test_support::isolate_config_dir;
use editor_core::{
    AsyncEvent, Command, ConfirmChoice, CursorMove, EditorState, EncodingId, IpcOpenRequest,
    KeyStroke, LineEnding, Selection, SelectionSet, UiRequest,
};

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
    fs::write(user_settings_path(), "# my font\nfont_size = 18.0\n").unwrap();
    state.reload_config();
    state.execute_command(Command::ToggleLineNumbers);
    state.set_theme("Light (Clean)");
    // What the settings file watcher does next
    state.config_files_changed();
    assert!(!state.settings.show_line_numbers);

    let raw = fs::read_to_string(user_settings_path()).unwrap();
    assert!(raw.contains("# my font"), "{raw}");
    let state = window();
    assert_eq!(state.theme.name, "Light (Clean)");
    assert_eq!(state.settings.font_size, 18.0);
}

#[test]
fn settings_of_an_older_version_are_converted_once() {
    let _guard = isolated();
    fs::create_dir_all(config_dir()).unwrap();
    let _ = fs::remove_file(user_settings_path());
    let old = config_dir().join("settings.json");

    // Can't be read: reported, and nothing hides it, not even picking a theme
    fs::write(&old, "{ broken").unwrap();
    let mut state = window();
    let status = state.status_message.clone().unwrap();
    assert!(status.contains("settings.json"), "{status}");
    state.set_theme("Light (Clean)");
    assert!(!user_settings_path().exists());

    let json = "{\n    // mine\n    \"font_size\": 18.0\n}\n";
    fs::write(&old, json).unwrap();
    assert_eq!(window().settings.font_size, 18.0);
    assert_eq!(fs::read_to_string(&old).unwrap(), json);

    // From now on only the new file counts
    fs::write(&old, "{\"font_size\": 30.0}").unwrap();
    assert_eq!(window().settings.font_size, 18.0);
    fs::remove_file(&old).unwrap();
}

#[test]
fn reopening_with_an_encoding_asks_before_dropping_changes() {
    let _guard = isolated();
    let mut state = window();
    state.open_file(temp_file("reopen", b"disk"));
    state.type_text("unsaved ");

    state.reopen_active_with_encoding(EncodingId::Windows1250);
    let dialog = state.confirm_close.clone().expect("a prompt");
    assert!(dialog.message().0.contains("Windows-1250"), "{dialog:?}");
    // The focused button is the harmless one
    assert_eq!(
        dialog.buttons()[dialog.selected_btn].1,
        ConfirmChoice::Cancel
    );
    assert_eq!(dialog.choice_for_key("n"), Some(ConfirmChoice::Cancel));
    assert_eq!(dialog.choice_for_key("s"), None);
    state.resolve_confirm_close(ConfirmChoice::Cancel);
    assert_eq!(text(&state), "unsaved disk");
    assert_eq!(state.active_doc().encoding, EncodingId::Utf8);

    state.reopen_active_with_encoding(EncodingId::Windows1250);
    state.resolve_confirm_close(ConfirmChoice::DontSave);
    assert_eq!(text(&state), "disk");
    assert_eq!(state.active_doc().encoding, EncodingId::Windows1250);
    assert_eq!(state.documents.len(), 1);

    // Nothing to lose, nothing to ask
    state.reopen_active_with_encoding(EncodingId::Utf8);
    assert!(state.confirm_close.is_none());
    assert_eq!(state.active_doc().encoding, EncodingId::Utf8);
}

#[test]
fn a_line_ending_changed_during_a_save_stays_unsaved() {
    let _guard = isolated();
    let path = temp_file("eol_race", b"a\nb\n");
    let mut state = window();
    state.open_file(path.clone());
    let (sink, rx) = channel_sink();
    state.set_async_sink(sink);
    state.type_text("x");
    state.execute_command(Command::Save);
    state.active_doc_mut().set_line_ending(LineEnding::Crlf);
    let saved = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(saved, AsyncEvent::FileSaved { .. }));
    state.apply_async_event(saved);
    assert!(state.active_doc().is_dirty());
    state.active_doc_mut().save(false).unwrap();
    assert!(!state.active_doc().is_dirty());
    assert_eq!(fs::read(&path).unwrap(), b"xa\r\nb\r\n");
}

#[test]
fn waiting_ignores_files_that_did_not_open() {
    let _guard = isolated();
    let mut state = window();
    state.type_text("unrelated");
    let token = std::sync::Arc::new(());
    let mut wait_for = |files: Vec<PathBuf>| {
        let req = IpcOpenRequest {
            files: files.into_iter().map(|p| (p, None, None)).collect(),
            stdin_bytes: None,
            wait: true,
        };
        state.apply_ipc_request_with_wait(req, Some(token.clone()));
        let waited = state.documents.iter().filter(|d| !d.wait_tokens.is_empty());
        waited.map(|d| d.display_title()).collect::<Vec<_>>()
    };
    // A directory can't be opened
    assert!(wait_for(vec![config_dir()]).is_empty());
    assert_eq!(std::sync::Arc::strong_count(&token), 1);
    let good = temp_file("waited", b"x");
    let name = good.file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(wait_for(vec![config_dir(), good]), [name]);
}

#[test]
fn invalid_keymap_entries_do_not_disable_the_others() {
    let _guard = isolated();
    let _ = window(); // creates the config directory
    fs::write(
        editor_core::config::user_keymap_path(),
        r#"
[[bindings]]
keys = ["ctrl+j"]
command = "nope"
[[bindings]]
keys = ["ctrl+"]
command = "save"
[[bindings]]
keys = ["ctrl+u"]
command = "save"
"#,
    )
    .unwrap();
    let state = window();
    let key = KeyStroke::parse("ctrl+u").unwrap();
    assert_eq!(state.keymap.lookup_single(&key), Some(Command::Save));
    let status = state.status_message.unwrap();
    assert!(status.contains("entry 1") && status.contains("nope"));
    assert!(status.contains("entry 2") && !status.contains("entry 3"));
    assert!(status.len() < 200, "{status}");
}

#[test]
fn a_keymap_of_an_older_version_is_converted() {
    let _guard = isolated();
    fs::create_dir_all(config_dir()).unwrap();
    let path = editor_core::config::user_keymap_path();
    let _ = fs::remove_file(&path);
    let old = config_dir().join("keymap.json");

    // Can't be read: reported, and nothing hides it
    fs::write(&old, "[ broken").unwrap();
    let status = window().status_message.unwrap();
    assert!(status.contains("keymap.json"), "{status}");
    assert!(!path.exists());

    let json = r#"[
        // mine
        { "keys": ["ctrl+u"], "command": "save" },
        { "keys": ["ctrl+j"], "command": "nope" },
        { "keys": ["ctrl+k", "ctrl+\\"], "command": "new_tab" }
    ]"#;
    fs::write(&old, json).unwrap();
    let state = window();
    let key = |spec| KeyStroke::parse(spec).unwrap();
    let km = &state.keymap;
    assert_eq!(km.lookup_single(&key("ctrl+u")), Some(Command::Save));
    let chord = km.lookup_chord(&key("ctrl+k"), &key("ctrl+\\"));
    assert_eq!(chord, Some(Command::NewTab));
    // The invalid entry is still there to be corrected
    assert!(state.status_message.unwrap().contains("entry 2"));
    let toml = fs::read_to_string(&path).unwrap();
    assert_eq!(toml.matches("\n[[bindings]]\n").count(), 3, "{toml}");
    assert_eq!(fs::read_to_string(&old).unwrap(), json);

    // A misspelt table is reported, not ignored
    fs::write(&path, "[[binding]]\nkeys = [\"ctrl+u\"]\n").unwrap();
    let status = window().status_message.unwrap();
    assert!(status.contains("keymap.toml"), "{status}");
    fs::remove_file(&old).unwrap();
    fs::remove_file(&path).unwrap();
}

#[test]
fn an_unreadable_backup_is_moved_to_recovery() {
    let _guard = isolated();
    let mut state = EditorState::new(&[]);
    state.type_text("precious");
    state.save_session().unwrap();
    let backup = fs::read_dir(hot_exit_dir()).unwrap().next();
    fs::write(backup.unwrap().unwrap().path(), b"precious \xff").unwrap();

    for run in 0..3 {
        let mut state = EditorState::new(&[]);
        let warned = state.status_message.is_some();
        assert_eq!(warned, run == 0, "{:?}", state.status_message);
        state.type_text("more");
        state.save_session().unwrap();
    }
    let kept: Vec<_> = fs::read_dir(config_dir().join("recovery"))
        .unwrap()
        .map(|f| fs::read(f.unwrap().path()).unwrap())
        .collect();
    assert_eq!(kept, [b"precious \xff"]);
}

/// `(line, column)` of the caret after each of `n` moves.
fn walk(state: &mut EditorState, dir: CursorMove, n: usize) -> Vec<(usize, usize)> {
    let doc = state.active_doc_mut();
    let mut step = || {
        doc.move_cursors(dir, false, false);
        doc.buffer.char_to_line_col(doc.selections.primary().head)
    };
    (0..n).map(|_| step()).collect()
}

fn wrapped(content: &str, cols: usize) -> EditorState {
    let mut state = window();
    let doc = state.active_doc_mut();
    doc.insert_text(content, None);
    doc.word_wrap = true;
    let tab_size = doc.tab_size;
    let rope = doc.buffer.rope().clone();
    doc.wrap_index.get_mut().update(&rope, cols, tab_size);
    state
}

#[test]
fn up_and_down_follow_wrapped_rows() {
    let _guard = isolated();
    // Rows at 10 columns: 0123456789 | abcdefghij | KL, then "xy", then "0123456789ab"
    let mut state = wrapped("0123456789abcdefghijKL\nxy\n0123456789ab", 10);
    state.active_doc_mut().go_to_line_col(1, Some(5));
    let down = walk(&mut state, CursorMove::Down, 6);
    // The column is kept through shorter rows; the last step goes to the end of the text
    assert_eq!(down, [(0, 14), (0, 22), (1, 2), (2, 4), (2, 12), (2, 12)]);
    let up = walk(&mut state, CursorMove::Up, 6);
    assert_eq!(up, [(2, 4), (1, 2), (0, 22), (0, 14), (0, 4), (0, 0)]);

    // From the first column every step still reaches the next row
    state.active_doc_mut().go_to_line_col(1, None);
    let down = walk(&mut state, CursorMove::Down, 3);
    assert_eq!(down, [(0, 11), (0, 21), (1, 0)]);

    // Pages count rows too
    state.active_doc_mut().go_to_line_col(1, Some(5));
    assert_eq!(walk(&mut state, CursorMove::PageDown(4), 1), [(2, 4)]);
    assert_eq!(walk(&mut state, CursorMove::PageUp(3), 1), [(0, 14)]);

    // Without wrapping, by lines
    state.active_doc_mut().word_wrap = false;
    state.active_doc_mut().go_to_line_col(1, Some(2));
    assert_eq!(walk(&mut state, CursorMove::Down, 1), [(1, 1)]);
}

/// Up and Down always change the row by exactly one, whatever the characters.
#[test]
fn vertical_moves_never_get_stuck_or_skip_rows() {
    let _guard = isolated();
    let content =
        "\tone\ttwo \u{6f22}\u{5b57}\u{6f22}\u{5b57}\u{6f22}\u{5b57} e\u{301}e\u{301}e\u{301}\n\n"
            .repeat(3)
            + &"e\u{301}".repeat(9)
            + "\nend";
    for cols in [7, 10, 11] {
        for start in 0..12 {
            let mut state = wrapped(&content, cols);
            let doc = state.active_doc_mut();
            doc.selections = SelectionSet::single(doc.buffer.next_grapheme_boundary(start));
            let row = |doc: &editor_core::Document| {
                let head = doc.selections.primary().head;
                let (line, col) = doc.buffer.char_to_line_col(head);
                let index = doc.wrap_index.borrow();
                (index.row_of(line, col), index.total_rows() - 1)
            };
            let (first, last) = row(doc);
            for want in first + 1..=last {
                doc.move_cursors(CursorMove::Down, false, false);
                assert_eq!(row(doc).0, want, "cols {cols}, start {start}");
            }
            for want in (0..last).rev() {
                doc.move_cursors(CursorMove::Up, false, false);
                assert_eq!(row(doc).0, want, "cols {cols}, start {start}");
            }
        }
    }
}

#[test]
fn moving_lines_moves_those_of_every_cursor() {
    let _guard = isolated();
    let mut state = window();
    let doc = state.active_doc_mut();
    doc.insert_text("a\nbb\nccc\ndd\ne", None);
    let carets = |doc: &editor_core::Document| -> Vec<(usize, usize)> {
        let sels = doc.selections.selections().iter();
        sels.map(|s| doc.buffer.char_to_line_col(s.head)).collect()
    };
    let at = |doc: &editor_core::Document, line, col| {
        Selection::caret(doc.buffer.line_col_to_char(line, col))
    };
    doc.selections = SelectionSet::from_vec(vec![at(doc, 1, 1), at(doc, 4, 1)], 0);
    doc.move_lines_up();
    assert_eq!(doc.buffer.to_string_full(), "bb\na\nccc\ne\ndd");
    assert_eq!(carets(doc), [(0, 1), (3, 1)]);
    // The first block is at the top already; the other one still moves
    doc.move_lines_up();
    assert_eq!(doc.buffer.to_string_full(), "bb\na\ne\nccc\ndd");
    assert_eq!(carets(doc), [(0, 1), (2, 1)]);
    doc.move_lines_down();
    assert_eq!(doc.buffer.to_string_full(), "a\nbb\nccc\ne\ndd");
    assert_eq!(carets(doc), [(1, 1), (3, 1)]);
    // One undo step each
    doc.undo();
    assert_eq!(doc.buffer.to_string_full(), "bb\na\ne\nccc\ndd");

    // Neighbouring lines move together
    doc.selections = SelectionSet::from_vec(vec![at(doc, 1, 0), at(doc, 2, 0)], 1);
    doc.move_lines_down();
    assert_eq!(doc.buffer.to_string_full(), "bb\nccc\na\ne\ndd");
    assert_eq!(carets(doc), [(2, 0), (3, 0)]);
}
