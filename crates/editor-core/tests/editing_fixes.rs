//! Regression tests for Replace All, whitespace trimming, reload undo, change detection,
//! multi-cursor edits and the Find "In Selection" scope.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use editor_core::test_support::isolate_config_dir;
use editor_core::{search::MAX_FIND_MATCHES, Command, EditorState, Selection, SelectionSet};

fn empty_state() -> EditorState {
    isolate_config_dir();
    EditorState::new_with_options(&[], false)
}

fn open(path: &Path) -> EditorState {
    isolate_config_dir();
    EditorState::new_with_options(&[(path.to_path_buf(), None, None)], false)
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("subnotepad_fixes_{}_{name}", std::process::id()))
}

fn change_outside(path: &Path, text: &str, secs: u64) {
    fs::write(path, text).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(secs))
        .unwrap();
}

fn text(state: &EditorState) -> String {
    state.active_doc().buffer.to_string_full()
}

fn cursor(state: &EditorState) -> (usize, usize) {
    let doc = state.active_doc();
    doc.buffer.char_to_line_col(doc.selections.primary().head)
}

#[test]
fn replace_all_is_not_limited_to_the_highlight_cap() {
    let mut state = empty_state();
    let count = MAX_FIND_MATCHES + 500;
    state
        .active_doc_mut()
        .insert_text(&"x\n".repeat(count), None);
    state.execute_command(Command::OpenReplace);
    state.find.find_input.set_text("x".into());
    state.find.replace_input.set_text("y".into());
    state.replace_all();
    assert_eq!(text(&state), "y\n".repeat(count));
}

#[test]
fn trimming_whitespace_keeps_the_cursor_on_the_same_text() {
    let mut state = empty_state();
    state
        .active_doc_mut()
        .insert_text("aaa     \nbbb     \nccc ddd", None);
    state.active_doc_mut().go_to_line_col(3, Some(5));
    state.active_doc_mut().trim_trailing_whitespace();
    assert_eq!(text(&state), "aaa\nbbb\nccc ddd");
    assert_eq!(cursor(&state), (2, 4));

    // A cursor inside the removed whitespace lands at the new end of its line
    let mut state = empty_state();
    state.active_doc_mut().insert_text("ab      \ncd", None);
    state.active_doc_mut().go_to_line_col(1, Some(6));
    state.active_doc_mut().trim_trailing_whitespace();
    assert_eq!(cursor(&state), (0, 2));
}

#[test]
fn reload_can_be_undone_and_redone() {
    for (before, after) in [
        ("one\ntwo\nthree\n", "one\nTWO and more\nthree\n"),
        ("aaaa", "aa"),
        ("aa", "aaaa"),
        ("log\n", "log\nappended\n"),
        ("zażółć", ""),
    ] {
        let path = temp_path("reload.txt");
        fs::write(&path, before).unwrap();
        let mut state = open(&path);
        change_outside(&path, after, 5);
        assert!(state.check_external_modifications());
        assert_eq!(text(&state), after);
        assert!(!state.active_doc().is_dirty());

        assert!(state.active_doc_mut().undo());
        assert_eq!(text(&state), before);
        assert!(state.active_doc().is_dirty());
        assert!(state.active_doc_mut().redo());
        assert_eq!(text(&state), after);
        assert!(!state.active_doc().is_dirty());
        let _ = fs::remove_file(&path);
    }
}

#[test]
fn outside_change_is_reported_once_per_change() {
    let path = temp_path("once.txt");
    fs::write(&path, "original").unwrap();
    let mut state = open(&path);
    state.active_doc_mut().insert_text("mine ", None);

    change_outside(&path, "theirs", 5);
    assert!(state.check_external_modifications());
    assert!(!state.check_external_modifications());
    change_outside(&path, "theirs again", 10);
    assert!(state.check_external_modifications());

    // Noticing the change must not disarm the overwrite warning
    state.execute_command(Command::Save);
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs again");
    let _ = fs::remove_file(&path);
}

#[test]
fn smart_highlights_follow_edits() {
    let mut state = empty_state();
    state.active_doc_mut().insert_text("foo bar foo", None);
    state.active_doc_mut().go_to_line_col(1, Some(1));
    state.active_doc_mut().quick_add_next();
    let first = state.smart_highlights().len();
    assert_eq!(state.smart_highlights().len(), first);

    state.active_doc_mut().go_to_line_col(1, Some(12));
    state.active_doc_mut().insert_text(" foo", None);
    state.active_doc_mut().go_to_line_col(1, Some(1));
    state.active_doc_mut().quick_add_next();
    assert_eq!(state.smart_highlights().len(), first + 1);
}

fn carets(state: &mut EditorState, positions: &[usize]) {
    let sels = positions.iter().map(|&p| Selection::caret(p)).collect();
    state.active_doc_mut().selections = SelectionSet::from_vec(sels, 0);
}

#[test]
fn word_deletes_from_neighbouring_carets_remove_each_char_once() {
    let mut state = empty_state();
    state.active_doc_mut().insert_text("hello world", None);

    // Both carets reach back to the start of "hello"
    carets(&mut state, &[3, 5]);
    state.active_doc_mut().backspace(true);
    assert_eq!(text(&state), " world");
    state.active_doc_mut().undo();
    assert_eq!(text(&state), "hello world");

    // Both carets reach forward to the end of "hello"
    carets(&mut state, &[0, 2]);
    state.active_doc_mut().delete_forward(true);
    assert_eq!(text(&state), " world");
}

#[test]
fn duplicating_with_two_carets_on_one_line_copies_it_once() {
    let mut state = empty_state();
    state.active_doc_mut().insert_text("abc\nxyz", None);
    carets(&mut state, &[0, 2]);
    state.active_doc_mut().duplicate_lines();
    assert_eq!(text(&state), "abc\nabc\nxyz");
}

#[test]
fn undo_leaves_a_read_only_buffer_alone() {
    let mut state = empty_state();
    state.active_doc_mut().insert_text("typed", None);
    state.active_doc_mut().read_only = true;
    assert!(!state.active_doc_mut().undo());
    assert_eq!(text(&state), "typed");
}

/// Select lines 1-2 of "foo foo\nfoo\nfoo" and open Replace, which scopes Find to them.
fn replace_in_first_two_lines(replacement: &str) -> EditorState {
    let mut state = empty_state();
    state
        .active_doc_mut()
        .insert_text("foo foo\nfoo\nfoo", None);
    state.active_doc_mut().selections = SelectionSet::from_selection(Selection::range(0, 11));
    state.open_find_panel(true);
    assert!(state.find.options.in_selection);
    state.find.find_input.set_text("foo".into());
    state.find.replace_input.set_text(replacement.into());
    state.find.invalidate();
    state
}

#[test]
fn find_scope_follows_replacements_inside_it() {
    let mut state = replace_in_first_two_lines("x");
    for _ in 0..10 {
        state.replace_one();
    }
    // The shrinking replacements must not pull the third line into the scope
    assert_eq!(text(&state), "x x\nx\nfoo");

    let mut state = replace_in_first_two_lines("quux");
    for _ in 0..10 {
        state.replace_one();
    }
    // Growing replacements keep every original match in scope, and only those
    assert_eq!(text(&state), "quux quux\nquux\nfoo");
}

#[test]
fn find_scope_is_dropped_when_switching_tabs() {
    let mut state = replace_in_first_two_lines("x");
    state.execute_command(Command::NewTab);
    state
        .active_doc_mut()
        .insert_text("foo foo foo foo foo foo foo", None);
    state.refresh_find_matches_blocking();
    assert!(!state.find.options.in_selection);
    assert_eq!(state.find.matches.len(), 7);
}
