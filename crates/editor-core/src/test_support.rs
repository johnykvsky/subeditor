//! Helpers shared by tests across both crates.

use std::sync::Once;

/// Point the config directory at a throwaway location, so tests never read or write the
/// developer's real settings and session. Call before creating an `EditorState`.
pub fn isolate_config_dir() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let dir =
            std::env::temp_dir().join(format!("subnotepad_test_config_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("SUBNOTEPAD_CONFIG_DIR", dir);
    });
}

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{AsyncEvent, AsyncSink, EditorState};

/// A sink that queues background events for `pump_until`.
pub fn channel_sink() -> (AsyncSink, Receiver<AsyncEvent>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let sink: AsyncSink = Arc::new(move |ev| {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(ev);
    });
    (sink, rx)
}

/// Apply background events to `state` until `done` holds. Panics after 10 s.
pub fn pump_until(
    state: &mut EditorState,
    rx: &Receiver<AsyncEvent>,
    mut done: impl FnMut(&EditorState) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(state) {
        let left = deadline.saturating_duration_since(Instant::now());
        let ev = rx
            .recv_timeout(left)
            .expect("background work did not finish");
        state.apply_async_event(ev);
    }
}

/// Small deterministic PRNG (xorshift64*) for randomized tests: a failing seed reproduces exactly.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in `0..n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}
