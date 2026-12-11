//! Randomized checks of the editing commands against undo/redo: whatever sequence of multi-caret
//! edits runs, selections stay inside the text, undoing everything restores the original exactly,
//! every intermediate undo state is one the user actually saw, and redoing everything returns to
//! the final text. Failures print the seed, which replays the same sequence.

use editor_core::test_support::{isolate_config_dir, Rng};
use editor_core::{Document, EditorState, Selection, SelectionSet};

const POOL: &[&str] = &[
    "a",
    "Zz",
    " ",
    "\t",
    "\n",
    "é",
    "日本",
    "😀",
    "foo bar",
    "  indented\n",
    "\n\n",
    "x\ty",
];

/// Up to `max_pieces` random snippets (at least `min`).
fn random_text(rng: &mut Rng, min: usize, max_pieces: usize) -> String {
    let n = min + rng.below(max_pieces - min + 1);
    (0..n).map(|_| *rng.pick(POOL)).collect()
}

fn random_selections(rng: &mut Rng, len: usize) -> SelectionSet {
    let count = 1 + rng.below(4);
    let sels: Vec<Selection> = (0..count)
        .map(|_| {
            let a = rng.below(len + 1);
            if rng.below(3) == 0 {
                Selection::caret(a)
            } else {
                Selection::range(a, rng.below(len + 1))
            }
        })
        .collect();
    SelectionSet::from_vec(sels, 0)
}

/// Apply one random command; returns its name for failure messages.
fn random_edit(rng: &mut Rng, doc: &mut Document) -> &'static str {
    let len = doc.buffer.len_chars();
    doc.selections = random_selections(rng, len);
    match rng.below(15) {
        0 | 1 => {
            let t = random_text(rng, 1, 3);
            doc.insert_text(&t, None);
            "insert"
        }
        2 => {
            let t = random_text(rng, 1, 1);
            doc.overwrite_text(&t, None);
            "overwrite"
        }
        3 => {
            doc.backspace(rng.below(2) == 0);
            "backspace"
        }
        4 => {
            doc.delete_forward(rng.below(2) == 0);
            "delete"
        }
        5 => {
            doc.insert_newline(rng.below(2) == 0);
            "newline"
        }
        6 => {
            let t = random_text(rng, 1, 4);
            doc.paste_text(&t);
            "paste"
        }
        7 => {
            doc.cut_text();
            "cut"
        }
        8 => {
            doc.duplicate_lines();
            "duplicate"
        }
        9 => {
            doc.delete_lines();
            "delete_lines"
        }
        10 => {
            doc.move_lines_up();
            "move_up"
        }
        11 => {
            doc.move_lines_down();
            "move_down"
        }
        12 => {
            doc.indent_lines();
            "indent"
        }
        13 => {
            doc.unindent_lines();
            "unindent"
        }
        _ => {
            doc.insert_tab();
            "tab"
        }
    }
}

fn assert_selections_in_bounds(doc: &Document, ctx: &str) {
    let len = doc.buffer.len_chars();
    assert!(!doc.selections.is_empty(), "{ctx}: no selections");
    for s in doc.selections.selections() {
        assert!(
            s.anchor <= len && s.head <= len,
            "{ctx}: selection {s:?} outside text of {len} chars"
        );
    }
}

#[test]
fn random_edits_undo_and_redo_exactly() {
    isolate_config_dir();
    let mut state = EditorState::new_with_options(&[], false);
    for seed in 0..1000u64 {
        let mut rng = Rng::new(seed);
        let doc = state.active_doc_mut();
        doc.select_all();
        let original = random_text(&mut rng, 0, 11);
        doc.paste_text(&original);
        doc.history.clear();
        let original = doc.buffer.to_string_full();

        // Every text the user could have seen, in order
        let mut seen = vec![original.clone()];
        let mut log = Vec::new();
        for _ in 0..1 + rng.below(25) {
            let name = random_edit(&mut rng, doc);
            log.push(name);
            let ctx = format!("seed {seed}, after {log:?}");
            assert_selections_in_bounds(doc, &ctx);
            let text = doc.buffer.to_string_full();
            if seen.last() != Some(&text) {
                seen.push(text);
            }
        }
        let ctx = format!("seed {seed}, edits {log:?}");
        let final_text = doc.buffer.to_string_full();

        // Undo walks back through states the user saw, ending at the original
        let mut cursor = seen.len() - 1;
        while doc.undo() {
            assert_selections_in_bounds(doc, &ctx);
            let text = doc.buffer.to_string_full();
            // (an edit may leave the text as it was, e.g. swapping two identical lines)
            let found = seen[..=cursor].iter().rposition(|t| *t == text);
            cursor =
                found.unwrap_or_else(|| panic!("{ctx}: undo produced an unseen text {text:?}"));
        }
        assert_eq!(doc.buffer.to_string_full(), original, "{ctx}: undo all");
        assert!(!doc.is_dirty(), "{ctx}: clean after undoing everything");

        while doc.redo() {
            assert_selections_in_bounds(doc, &ctx);
        }
        assert_eq!(doc.buffer.to_string_full(), final_text, "{ctx}: redo all");
    }
}
