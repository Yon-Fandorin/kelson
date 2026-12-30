//! Tracks export failures and recovery for one OTLP signal.

use std::sync::atomic::{AtomicBool, Ordering};

// Whether the last export of one signal failed, so that a transport reports the first
// failure and the recovery once.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    // Records whether an export failed and returns whether that differs from the one before.
    pub fn changes(&self, failed: bool) -> bool {
        self.0.swap(failed, Ordering::Relaxed) != failed
    }
}
