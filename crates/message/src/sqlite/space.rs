//! The writer samples free space while busy and while waiting for work.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use tracing::warn;

pub struct Monitor {
    path: PathBuf,
    minimum: Option<u64>,
    next: Instant,
    failed: bool,
}

impl Monitor {
    pub fn new(root: &Path, minimum: Option<u64>) -> Self {
        Self {
            path: root.join("data"),
            minimum,
            next: Instant::now(),
            failed: false,
        }
    }

    pub fn check(&mut self, pressure: &AtomicBool) -> Duration {
        let now = Instant::now();
        if self.next > now {
            return self.next - now;
        }

        let interval = Duration::from_secs(1);
        self.next = now + interval;

        match fs2::statvfs(&self.path) {
            Ok(stats) => {
                self.failed = false;
                let free = stats.available_space();
                let total = stats.total_space();
                let before = pressure.load(Ordering::Relaxed);
                let after = paused(before, free, total, self.minimum);
                if before != after {
                    pressure.store(after, Ordering::Relaxed);
                    let minimum = threshold(total, self.minimum);
                    if after {
                        warn!(
                            free,
                            minimum,
                            resume_at = minimum.saturating_mul(2),
                            "new submissions paused, free disk space until available bytes reach resume_at"
                        );
                    } else {
                        warn!(
                            free,
                            minimum,
                            "journal submissions resumed, keep free space above the minimum"
                        );
                    }
                }
            },
            Err(error) if !self.failed => {
                self.failed = true;
                warn!(%error, "cannot measure journal free space, check access to the directory");
            },
            Err(_) => {},
        }

        interval
    }
}

fn threshold(total: u64, minimum: Option<u64>) -> u64 {
    minimum.unwrap_or_else(|| (total / 20).min(1 << 30))
}

pub fn paused(before: bool, free: u64, total: u64, minimum: Option<u64>) -> bool {
    let limit = threshold(total, minimum);
    free < if before {
        limit.saturating_mul(2)
    } else {
        limit
    }
}
