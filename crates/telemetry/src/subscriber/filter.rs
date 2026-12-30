//! Shares the current log filter and its cached maximum level.

use std::sync::{
    PoisonError, RwLock,
    atomic::{AtomicU8, Ordering},
};

use tracing::{Level, Metadata};
use tracing_subscriber::{
    Layer, Registry,
    filter::{LevelFilter, Targets},
};

use super::directives::parse_filter;
use crate::Error;

// Every handle and the installed subscriber share one filter. Each event
// otherwise takes the read lock, which contends across threads, so the
// filter also caches the most verbose level any directive enables. An event
// above that level skips the lock.
pub struct Filter {
    targets: RwLock<Targets>,
    max: AtomicU8,
}

impl Filter {
    pub fn new(level: &str) -> Result<Self, Error> {
        let targets = parse_filter(level)?;
        let max = max_verbosity(&targets);

        Ok(Self {
            targets: RwLock::new(targets),
            max: AtomicU8::new(max),
        })
    }

    pub fn enables(&self, metadata: &Metadata<'_>) -> bool {
        let level = metadata.level();
        if verbosity(LevelFilter::from_level(*level)) > self.max.load(Ordering::Acquire) {
            return false;
        }

        self.targets
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .would_enable(metadata.target(), level)
    }

    pub fn replace(&self, level: &str) -> Result<(), Error> {
        let targets = parse_filter(level)?;
        let max = max_verbosity(&targets);

        let mut current = self.targets.write().unwrap_or_else(PoisonError::into_inner);
        *current = targets;
        // Store under the lock so concurrent replacements leave the cached
        // level matching the filter that wins.
        self.max.store(max, Ordering::Release);

        Ok(())
    }
}

// Returns the cached level for a filter. A repeated directive can leave the
// hint above the effective level, which only lets more events reach the lock.
fn max_verbosity(targets: &Targets) -> u8 {
    verbosity(<Targets as Layer<Registry>>::max_level_hint(targets).unwrap_or(LevelFilter::TRACE))
}

// Orders levels from 0 for OFF to 5 for TRACE.
fn verbosity(level: LevelFilter) -> u8 {
    match level.into_level() {
        None => 0,
        Some(Level::ERROR) => 1,
        Some(Level::WARN) => 2,
        Some(Level::INFO) => 3,
        Some(Level::DEBUG) => 4,
        // TRACE is the only remaining level.
        Some(_) => 5,
    }
}
