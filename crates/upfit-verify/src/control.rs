//! Progress and cancel of a run that works on another thread (the app's window).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

/// What a run is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Looking through folders: `done` files so far, `total` is not known.
    Finding,
    /// Reading files: `done` of `total`.
    Reading,
    /// Comparing: `done` of `total` groups of checks.
    Checking,
}

/// Shared by the thread that runs and the one that watches.
#[derive(Debug, Default)]
pub struct Control {
    cancel: AtomicBool,
    stage: AtomicU32,
    done: AtomicUsize,
    total: AtomicUsize,
    /// Test hook: wait this many milliseconds before each file, to have time to cancel.
    slow_ms: AtomicU32,
}

impl Control {
    /// Ask the run to stop. It returns `None` at its next step and has written nothing.
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    /// (stage, done, total); total 0 = not known.
    pub fn progress(&self) -> (Stage, usize, usize) {
        let s = match self.stage.load(Relaxed) {
            0 => Stage::Finding,
            1 => Stage::Reading,
            _ => Stage::Checking,
        };
        (s, self.done.load(Relaxed), self.total.load(Relaxed))
    }
    pub fn slow(&self, ms: u32) {
        self.slow_ms.store(ms, Relaxed);
    }
    pub(crate) fn start(&self, s: Stage, total: usize) {
        self.done.store(0, Relaxed);
        self.total.store(total, Relaxed);
        self.stage.store(s as u32, Relaxed);
    }
    /// One more done; true = go on.
    pub(crate) fn step(&self) -> bool {
        self.done.fetch_add(1, Relaxed);
        let ms = self.slow_ms.load(Relaxed);
        if ms > 0 && !self.cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(ms as u64));
        }
        !self.cancelled()
    }
}
