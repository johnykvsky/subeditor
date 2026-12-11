use std::fs;
use std::path::PathBuf;

use editor_core::{
    encoding::{encode_str, EncodingId, LineEnding},
    Command, ConfirmChoice, EditorState, IpcOpenRequest, PaletteMode,
};

fn temp_file(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("subnotepad_test_{}_{}", std::process::id(), name));
    p
}

#[test]
fn test_reopen_and_save_with_encoding_end_to_end() {
    let path = temp_file("encoding.txt");
    let text = "Zażółć gęślą jaźń\r\nDruga linia";
    let (win1250_bytes, unrep) = encode_str(text, EncodingId::Windows1250);
    assert!(!unrep);
    fs::write(&path, &win1250_bytes).unwrap();

    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new(&[]);
    state.open_file(path.clone());

    // Reopen explicitly with Windows-1250
    let settings = state.settings.clone();
    let msg = state
        .active_doc_mut()
        .reopen_with_encoding(EncodingId::Windows1250, &settings)
        .unwrap();
    assert!(msg.contains("Windows-1250"));
    assert_eq!(state.active_doc().line_ending, LineEnding::Crlf);
    assert_eq!(
        state.active_doc().buffer.to_string_full(),
        "Zażółć gęślą jaźń\nDruga linia"
    );

    // Convert EOL to LF and Save with Encoding: UTF-8 with BOM
    state.active_doc_mut().set_line_ending(LineEnding::Lf);
    let save_msg = state
        .active_doc_mut()
        .save_with_encoding(EncodingId::Utf8Bom, false)
        .unwrap();
    assert!(save_msg.contains("UTF-8 BOM"));

    let disk_bytes = fs::read(&path).unwrap();
    assert!(disk_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_eq!(
        std::str::from_utf8(&disk_bytes[3..]).unwrap(),
        "Zażółć gęślą jaźń\nDruga linia"
    );

    let _ = fs::remove_file(&path);
}

#[test]
fn test_find_replace_preserve_case_find_all_and_single_undo() {
    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new(&[]);
    state
        .active_doc_mut()
        .insert_text("foo Foo FOO bar\nfoo_next FOO", None);

    state.open_find_panel(true);
    state.find.find_input.set_text("foo".into());
    state.find.replace_input.set_text("baz".into());
    state.find.options.whole_word = true;
    state.find.options.preserve_case = true;
    state.find.invalidate();
    state.refresh_find_matches();
    assert_eq!(state.find.matches.len(), 4);

    // Replace All with Preserve Case
    state.replace_all();
    assert_eq!(
        state.active_doc().buffer.to_string_full(),
        "baz Baz BAZ bar\nfoo_next BAZ"
    );

    // Single Undo reverses the entire Replace All
    state.execute_command(Command::Undo);
    assert_eq!(
        state.active_doc().buffer.to_string_full(),
        "foo Foo FOO bar\nfoo_next FOO"
    );

    // Find All -> Multi-Cursor!
    state.find.invalidate();
    state.find_all_to_cursors();
    assert_eq!(state.active_doc().selections.len(), 4);
    state.active_doc_mut().insert_text("qux", None);
    assert_eq!(
        state.active_doc().buffer.to_string_full(),
        "qux qux qux bar\nfoo_next qux"
    );
}

#[test]
fn test_command_palette_fuzzy_filtering_and_goto_line() {
    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new(&[]);
    state
        .active_doc_mut()
        .insert_text("line 1\nline 2\nline 3\nline 4\n", None);

    state.open_palette(PaletteMode::Commands);
    state.palette.input.set_text("reopen enc".into());
    state.rebuild_palette_items();
    assert!(!state.palette.items.is_empty());
    assert!(state.palette.items[0]
        .label
        .contains("Reopen with Encoding"));

    state.open_palette(PaletteMode::GoToLine);
    state.palette.input.set_text("3:4".into());
    state.confirm_palette();
    let (line, col) = state
        .active_doc()
        .buffer
        .char_to_line_col(state.active_doc().selections.primary().head);
    assert_eq!((line, col), (2, 3));
}

#[test]
fn test_syntax_highlighting_disabled_by_default() {
    let path = temp_file("sample.rs");
    fs::write(&path, "fn main() { println!(\"hi\"); }\n").unwrap();

    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new(&[]);
    assert!(!state.settings.syntax_highlighting);
    assert!(
        !state.syntax_mgr.is_loaded(),
        "SyntaxManager should not load grammars on startup"
    );
    state.open_file(path.clone());
    assert_eq!(state.active_doc().syntax_name, "Plain Text");
    assert!(
        !state.syntax_mgr.is_loaded(),
        "SyntaxManager should remain unloaded for Plain Text"
    );

    // Opening the Syntax palette lazily loads available grammars on demand
    state.open_palette(PaletteMode::Syntax);
    assert!(
        state.syntax_mgr.is_loaded(),
        "SyntaxManager should load once syntax list is requested"
    );

    let _ = fs::remove_file(&path);
}

#[test]
fn test_stdin_pipe_and_ipc_open_request() {
    let path = temp_file("ipc_target.txt");
    fs::write(&path, "first\nsecond\nthird\n").unwrap();

    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new_with_options(&[], false);
    assert_eq!(state.documents.len(), 1);
    assert!(state.active_doc().buffer.is_empty());

    let req = IpcOpenRequest {
        files: vec![(path.clone(), Some(2), Some(3))],
        stdin_bytes: Some(b"piped line 1\r\npiped line 2".to_vec()),
        wait: false,
    };
    let wire = req.to_json_line().unwrap();
    let decoded_req = IpcOpenRequest::from_json_line(&wire).unwrap();

    state.apply_ipc_request(decoded_req);

    // Tab 0 replaced empty untitled with `ipc_target.txt` at line 2, col 3;
    // Tab 1 opened the piped stdin content as a dirty untitled scratch buffer.
    assert_eq!(state.documents.len(), 2);
    assert_eq!(
        state.documents[0]
            .buffer
            .char_to_line_col(state.documents[0].selections.primary().head),
        (1, 2)
    );
    assert_eq!(state.active_tab, 1);
    assert!(state.active_doc().file_path.is_none());
    assert!(state.active_doc().is_dirty());
    assert_eq!(
        state.active_doc().buffer.to_string_full(),
        "piped line 1\npiped line 2"
    );

    let _ = fs::remove_file(&path);
}

#[test]
fn test_cli_open_at_exact_line_number() {
    let path = temp_file("twenty_five_lines.md");
    let content: String = (1..=30).map(|i| format!("Line {i}\n")).collect();
    fs::write(&path, &content).unwrap();

    editor_core::test_support::isolate_config_dir();
    let state = EditorState::new_with_options(&[(path.clone(), Some(20), None)], false);
    let (line_0, col_0) = state
        .active_doc()
        .buffer
        .char_to_line_col(state.active_doc().selections.primary().head);
    // 1-based line 20 == 0-based line 19, col 0
    assert_eq!((line_0 + 1, col_0 + 1), (20, 1));
    assert_eq!(
        state.active_doc().buffer.line_text_no_eol(line_0),
        "Line 20"
    );
    assert!(!state.active_doc().is_dirty());

    let _ = fs::remove_file(&path);
}

#[test]
fn test_close_dirty_tab_confirmation_flow() {
    let path = temp_file("dirty_close.txt");
    fs::write(&path, "original\n").unwrap();

    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new_with_options(&[(path.clone(), None, None)], false);
    state.active_doc_mut().insert_text("modified ", None);
    assert!(state.active_doc().is_dirty());

    // 1. Closing dirty tab opens confirmation dialog instead of losing changes
    state.execute_command(Command::CloseTab);
    assert!(state.confirm_close.is_some());
    assert_eq!(state.documents.len(), 1);
    assert_eq!(
        state.active_doc().file_path.as_ref(),
        Some(&path.canonicalize().unwrap_or(path.clone()))
    );

    // 2. Cancel keeps tab open with unsaved edits intact
    state.resolve_confirm_close(ConfirmChoice::Cancel);
    assert!(state.confirm_close.is_none());
    assert!(state.active_doc().is_dirty());

    // 3. Save writes edits to disk and closes the tab
    state.execute_command(Command::CloseTab);
    assert!(state.confirm_close.is_some());
    state.resolve_confirm_close(ConfirmChoice::Save);
    assert!(state.confirm_close.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "modified original\n");
    assert!(
        state.active_doc().file_path.is_none(),
        "replaced by fresh empty untitled tab"
    );

    // 4. Empty untitled tab closes without nagging; non-empty untitled tab prompts and Don't Save discards
    state.execute_command(Command::CloseTab);
    assert!(state.confirm_close.is_none());

    state
        .active_doc_mut()
        .insert_text("unsaved scratch notes", None);
    state.execute_command(Command::CloseTab);
    assert!(state.confirm_close.is_some());
    state.resolve_confirm_close(ConfirmChoice::DontSave);
    assert!(state.confirm_close.is_none());
    assert!(state.active_doc().buffer.is_empty());

    let _ = fs::remove_file(&path);
}

#[test]
fn test_pin_tab_close_helpers_copy_path_and_wait_token() {
    use editor_core::UiRequest;
    use std::sync::Arc;

    let files: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt", "d.txt"]
        .iter()
        .map(|name| {
            let p = temp_file(name);
            fs::write(&p, format!("content of {name}\n")).unwrap();
            p
        })
        .collect();

    let cli: Vec<(PathBuf, Option<usize>, Option<usize>)> =
        files.iter().map(|p| (p.clone(), None, None)).collect();
    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new_with_options(&cli, false);
    assert_eq!(state.documents.len(), 4);

    // Pin tab 2 (`c.txt`) -> moves to index 0 (leftmost) and resists normal Ctrl+W close
    state.toggle_pin_tab(2);
    assert!(state.documents[0].pinned);
    assert!(state.documents[0].display_title().ends_with("c.txt"));
    state.close_tab(0);
    assert_eq!(
        state.documents.len(),
        4,
        "pinned tab must be protected from accidental close"
    );

    // Copy file path & filename & open containing folder
    assert!(matches!(
        state.copy_tab_file_name(0),
        UiRequest::CopyToClipboard(ref s) if s.ends_with("c.txt")
    ));
    assert!(matches!(
        state.copy_tab_file_path(0),
        UiRequest::CopyToClipboard(ref s) if s.ends_with("c.txt")
    ));
    assert!(matches!(
        state.open_tab_containing_folder(0),
        UiRequest::OpenFolderInFileManager(_)
    ));

    // Close tabs to the right of index 2 (`b.txt`): closes `d.txt`, leaving `[c.txt (pinned), a.txt, b.txt]`
    state.close_tabs_to_right(2);
    assert_eq!(state.documents.len(), 3);

    // Close Others on `b.txt` (index 2): closes `a.txt`, keeps pinned `c.txt` and `b.txt`!
    state.close_other_tabs(2);
    assert_eq!(state.documents.len(), 2);
    assert!(state.documents[0].display_title().ends_with("c.txt"));
    assert!(state.documents[1].display_title().ends_with("b.txt"));

    // Wait token lifecycle (`--wait` / `-w`)
    let tok: Arc<dyn Send + Sync> = Arc::new(());
    state.select_tab(1);
    state.attach_wait_token_to_active(tok.clone());
    assert!(state.has_any_waited_tabs());
    assert_eq!(Arc::strong_count(&tok), 2);
    state.close_tab(1);
    assert!(!state.has_any_waited_tabs());
    assert_eq!(
        Arc::strong_count(&tok),
        1,
        "closing tab drops its wait token immediately"
    );

    for p in files {
        let _ = fs::remove_file(p);
    }
}

#[test]
fn test_config_sample_json_yaml_highlighting_and_live_toggle() {
    let cfg_path = temp_file("config.sample");
    let json_path = temp_file("app.json");
    let yaml_path = temp_file("service.yaml");

    fs::write(
        &cfg_path,
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n[remote \"origin\"]\n\turl = git@github.com:example/example-repo.git\n",
    )
    .unwrap();
    fs::write(
        &json_path,
        "{\n    // JSONC comment\n    \"host\": \"localhost\",\n    \"port\": 8080,\n    \"tls\": true\n}\n",
    )
    .unwrap();
    fs::write(
        &yaml_path,
        "server:\n  host: localhost\n  port: 8080\n  enabled: false\n",
    )
    .unwrap();

    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new_with_options(&[], false);
    state.settings.syntax_highlighting = true;

    state.open_file(cfg_path.clone());
    assert_eq!(state.active_doc().syntax_name, "INI / Config");

    state.open_file(json_path.clone());
    assert_eq!(state.active_doc().syntax_name, "JSON");

    state.open_file(yaml_path.clone());
    assert_eq!(state.active_doc().syntax_name, "YAML");

    for p in [&cfg_path, &json_path, &yaml_path] {
        let _ = fs::remove_file(p);
    }
}

#[test]
fn test_overwrite_insert_mode_toggle_editing_and_undo() {
    use editor_core::{Selection, SelectionSet};

    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new_with_options(&[], false);
    assert!(!state.overwrite_mode, "editor should start in Insert mode");

    state.active_doc_mut().insert_text("hello\nworld", None);
    state.active_doc_mut().selections = SelectionSet::single(0);

    // 1. Toggle Overwrite mode ON (`Ins`) and overwrite "he" -> "wo", plus keep typing past EOL
    state.execute_command(Command::ToggleOverwrite);
    assert!(state.overwrite_mode);

    state.type_text("w");
    state.type_text("o");
    assert_eq!(state.active_doc().buffer.to_string_full(), "wollo\nworld");
    assert_eq!(state.active_doc().selections.primary().head, 2);

    // Rapid consecutive overwrite keystrokes coalesce into a single undo transaction
    state.execute_command(Command::Undo);
    assert_eq!(state.active_doc().buffer.to_string_full(), "hello\nworld");
    assert_eq!(state.active_doc().selections.primary().head, 0);

    state.execute_command(Command::Redo);
    assert_eq!(state.active_doc().buffer.to_string_full(), "wollo\nworld");

    // 2. At end of line (right before '\n'), Overwrite mode appends before '\n' without eating '\n'
    state.active_doc_mut().selections = SelectionSet::single(5);
    state.type_text("!");
    assert_eq!(state.active_doc().buffer.to_string_full(), "wollo!\nworld");
    assert_eq!(state.active_doc().selections.primary().head, 6);

    // 3. Non-empty selection in Overwrite mode replaces only the selection
    state
        .active_doc_mut()
        .selections
        .set_primary(Selection::range(7, 11)); // "worl" in "world"
    state.type_text("BIR");
    assert_eq!(state.active_doc().buffer.to_string_full(), "wollo!\nBIRd");

    // 4. Multi-codepoint grapheme cluster (ZWJ family emoji) overwritten cleanly in one step
    state.new_tab();
    state.active_doc_mut().insert_text("a👨‍👩‍👧‍👦b", None);
    state.active_doc_mut().selections = SelectionSet::single(1);
    state.type_text("X");
    assert_eq!(state.active_doc().buffer.to_string_full(), "aXb");

    // 5. Multi-cursor overwrite across multiple lines
    state.new_tab();
    state.active_doc_mut().insert_text("cat\ndog\nfox", None);
    state.active_doc_mut().selections = SelectionSet::from_vec(
        vec![
            Selection::caret(0),
            Selection::caret(4),
            Selection::caret(8),
        ],
        0,
    );
    state.type_text("B");
    assert_eq!(state.active_doc().buffer.to_string_full(), "Bat\nBog\nBox");

    // 6. Paste still inserts even while Overwrite mode is ON
    state.active_doc_mut().selections = SelectionSet::single(0);
    state.active_doc_mut().paste_text(">>");
    assert_eq!(
        state.active_doc().buffer.to_string_full(),
        ">>Bat\nBog\nBox"
    );

    // 7. Toggle back to Insert mode (`Ins`)
    state.execute_command(Command::ToggleOverwrite);
    assert!(!state.overwrite_mode);
    state.active_doc_mut().selections = SelectionSet::single(2);
    state.type_text("S");
    assert_eq!(
        state.active_doc().buffer.to_string_full(),
        ">>SBat\nBog\nBox"
    );
}

fn async_state() -> (
    EditorState,
    std::sync::mpsc::Receiver<editor_core::AsyncEvent>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    editor_core::test_support::isolate_config_dir();
    let mut state = EditorState::new_with_options(&[], false);
    state.set_async_sink(std::sync::Arc::new(move |ev| {
        let _ = tx.lock().unwrap().send(ev);
    }));
    (state, rx)
}

fn pump_until(
    state: &mut EditorState,
    rx: &std::sync::mpsc::Receiver<editor_core::AsyncEvent>,
    done: impl Fn(&EditorState) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(state) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let ev = rx
            .recv_timeout(left)
            .expect("timed out waiting for background event");
        state.apply_async_event(ev);
    }
}

#[test]
fn test_background_open_goto_save_dirty_tracking_and_find() {
    let path = temp_file("async_big.txt");
    let content: String = (1..=30_000)
        .map(|i| format!("Line {i} needle\r\n"))
        .collect();
    assert!(content.len() as u64 >= editor_core::workspace::ASYNC_LOAD_MIN_BYTES);
    fs::write(&path, &content).unwrap();

    let (mut state, rx) = async_state();
    state.open_cli_target(path.clone(), Some(25), Some(3));

    // Placeholder tab appears immediately, read-only and loading, without blocking
    assert!(state.active_doc().loading.is_some());
    assert!(state.active_doc().read_only);
    assert!(state.active_doc().buffer.is_empty());

    pump_until(&mut state, &rx, |s| s.active_doc().loading.is_none());
    let doc = state.active_doc();
    assert!(!doc.read_only);
    assert!(!doc.is_dirty());
    assert_eq!(doc.line_ending, LineEnding::Crlf);
    assert_eq!(doc.buffer.len_lines(), 30_001);
    assert_eq!(
        doc.buffer.char_to_line_col(doc.selections.primary().head),
        (24, 2)
    );

    // Background Find: results arrive asynchronously for the exact query
    state.open_find_panel(false);
    state.find.find_input.set_text("needle".into());
    state.find.invalidate();
    state.refresh_find_matches();
    assert!(state.find.searching);
    pump_until(&mut state, &rx, |s| !s.find.searching);
    assert_eq!(state.find.matches.len(), 30_000);

    // Non-blocking save: keep typing while the snapshot is written; buffer stays dirty afterwards
    state.active_doc_mut().insert_text("EDIT1 ", None);
    state.execute_command(Command::Save);
    assert!(state.active_doc().saving.is_some());
    state.active_doc_mut().insert_text("EDIT2 ", None);
    pump_until(&mut state, &rx, |s| s.active_doc().saving.is_none());
    assert!(
        state.active_doc().is_dirty(),
        "edit made during the save must stay unsaved"
    );
    let on_disk = fs::read_to_string(&path).unwrap();
    assert!(on_disk.contains("EDIT1 "));
    assert!(!on_disk.contains("EDIT2 "));
    assert!(on_disk.contains("\r\n"), "CRLF must be preserved on disk");

    // A second save with no new edits marks it clean
    state.execute_command(Command::Save);
    pump_until(&mut state, &rx, |s| s.active_doc().saving.is_none());
    assert!(!state.active_doc().is_dirty());
    assert!(fs::read_to_string(&path).unwrap().contains("EDIT2 "));

    // Closing a tab mid-load cancels it and drops late events harmlessly
    state.open_file(temp_file("async_big.txt"));
    let _ = fs::remove_file(&path);
}

#[test]
fn test_background_load_cancelled_when_tab_closed() {
    let path = temp_file("async_cancel.txt");
    fs::write(&path, "x\n".repeat(400_000)).unwrap();
    let (mut state, rx) = async_state();
    state.open_file(path.clone());
    assert!(state.active_doc().loading.is_some());
    let idx = state.active_tab;
    state.force_close_tab(idx);
    // Any late events must be ignored without panicking
    while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
        state.apply_async_event(ev);
    }
    assert_eq!(state.documents.len(), 1);
    assert!(state.active_doc().buffer.is_empty());
    let _ = fs::remove_file(&path);
}
