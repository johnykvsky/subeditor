//! Repeatable timings of the operations that must stay fast on big files.
//!
//! ```text
//! cargo run --release -p editor-core --example bench            # print timings
//! cargo run --release -p editor-core --example bench -- --check # also fail over budget
//! ```
//!
//! Budgets are deliberately loose (several times a typical laptop) so CI machines pass; they catch
//! order-of-magnitude regressions such as an accidental quadratic loop, not small drifts.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use editor_core::search::{find_all_in_rope_cancellable, SearchOptions, MAX_FIND_MATCHES};
use editor_core::test_support::isolate_config_dir;
use editor_core::{Command, CursorMove, EditorState};

struct Bench {
    check: bool,
    failures: Vec<String>,
}

impl Bench {
    fn run<T>(&mut self, name: &str, budget: Duration, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let out = f();
        let took = start.elapsed();
        let over = took > budget;
        println!(
            "{name:<42} {:>9.1} ms   (budget {:>6} ms){}",
            took.as_secs_f64() * 1000.0,
            budget.as_millis(),
            if over { "  OVER" } else { "" }
        );
        if over {
            self.failures.push(name.to_string());
        }
        out
    }
}

/// About `bytes` of source-like text in lines of varying length.
fn code_like(bytes: usize) -> String {
    let mut s = String::with_capacity(bytes + 128);
    let mut i = 0u64;
    while s.len() < bytes {
        let indent = (i % 4) as usize * 4;
        let _ = writeln!(
            s,
            "{:indent$}let value_{i} = compute(alpha, \"needle {}\", {}); // é 日本",
            "",
            i % 97,
            i * 31 % 1000
        );
        i += 1;
    }
    s
}

fn open(path: &Path) -> EditorState {
    EditorState::new_with_options(&[(path.to_path_buf(), None, None)], false)
}

fn main() {
    let check = std::env::args().any(|a| a == "--check");
    isolate_config_dir();
    let dir: PathBuf =
        std::env::temp_dir().join(format!("subnotepad_bench_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut b = Bench {
        check,
        failures: Vec::new(),
    };
    let ms = Duration::from_millis;

    let big = dir.join("big.rs");
    fs::write(&big, code_like(50 << 20)).unwrap();
    let one_line = dir.join("one_line.json");
    fs::write(&one_line, "[1,\"x\",".repeat((5 << 20) / 7) + "0]").unwrap();
    let mid = dir.join("mid.rs");
    fs::write(&mid, code_like(10 << 20)).unwrap();

    let mut state = b.run("open 50 MB", ms(6000), || open(&big));
    let rope = state.active_doc().buffer.rope().clone();
    assert!(rope.len_bytes() >= 50 << 20, "the whole file is loaded");
    let plain = SearchOptions::default();
    let regex = SearchOptions {
        regex: true,
        ..SearchOptions::default()
    };
    let found = b.run("find all 'needle 42' in 50 MB", ms(3000), || {
        find_all_in_rope_cancellable(&rope, "needle 42", &plain, None, MAX_FIND_MATCHES, &|| {
            false
        })
        .unwrap()
    });
    assert!(!found.is_empty());
    b.run("find all regex in 50 MB", ms(6000), || {
        find_all_in_rope_cancellable(
            &rope,
            r"value_\d+7 =",
            &regex,
            None,
            MAX_FIND_MATCHES,
            &|| false,
        )
        .unwrap()
    });
    b.run("type 2000 chars at end of 50 MB", ms(2000), || {
        let doc = state.active_doc_mut();
        doc.move_cursors(CursorMove::DocEnd, false, false);
        for _ in 0..2000 {
            doc.type_text("x", false);
        }
    });
    b.run("save 50 MB", ms(6000), || {
        state.active_doc_mut().save(false).unwrap()
    });
    drop(state);

    b.run("open 5 MB single line", ms(4000), || open(&one_line));

    let mut state = open(&mid);
    state.execute_command(Command::OpenReplace);
    state.find.find_input.set_text("alpha".into());
    state.find.replace_input.set_text("beta".into());
    b.run("replace all (~180k matches) in 10 MB", ms(8000), || {
        state.replace_all()
    });
    let replaced = state.active_doc().buffer.to_string_full();
    assert!(!replaced.contains("alpha") && replaced.contains("beta"));
    b.run("undo replace all", ms(3000), || {
        state.active_doc_mut().undo()
    });
    b.run("redo replace all", ms(3000), || {
        state.active_doc_mut().redo()
    });

    let _ = fs::remove_dir_all(&dir);
    if b.check && !b.failures.is_empty() {
        eprintln!("over budget: {}", b.failures.join(", "));
        std::process::exit(1);
    }
}
