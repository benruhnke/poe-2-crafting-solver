//! Watching and stopping a running solve.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Error text of a solve that was stopped through `Control::cancel`.
pub const CANCELLED: &str = "cancelled";

/// Lets another thread watch and stop a running solve.
#[derive(Default)]
pub struct Control {
    cancel: AtomicBool,
    pub progress: Mutex<Progress>,
    /// Refuse models that need more memory than this (bytes, estimated). 0 = no limit.
    pub max_bytes: AtomicUsize,
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// What is running, e.g. "Finding item states".
    pub phase: String,
    pub states: usize,
    /// States found but not expanded yet.
    pub queued: usize,
    pub transitions: usize,
    /// Solve of the reveal-pick rounds (1 = first) and policy iteration within it.
    pub round: usize,
    pub iteration: usize,
    /// Best expected cost so far, one per policy iteration.
    pub costs: Vec<f64>,
}

impl Control {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }

    pub fn update(&self, f: impl FnOnce(&mut Progress)) {
        f(&mut self.progress.lock().unwrap());
    }
}
