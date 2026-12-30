//! Connects the application, the scheduler and handlers to one journal and its lease task.

use std::sync::{Arc, OnceLock, atomic::Ordering};

use tokio::{sync::mpsc, time::Instant};

use super::{lease::Shared, returns::Return, store::Database};
use crate::store::Lease;

#[derive(Clone)]
pub struct Attached {
    pub store: Database,
    pub shared: Arc<Shared>,
    pub returns: Arc<OnceLock<mpsc::UnboundedSender<Return>>>,
}

impl Attached {
    pub fn new(store: Database) -> Self {
        Self {
            store,
            shared: Arc::default(),
            returns: Arc::default(),
        }
    }

    pub fn set_clock(&self, clock: Arc<dyn crate::Clock>) {
        self.shared.wall.get_or_init(|| clock);
    }

    pub fn last_deadline(&self) -> Instant {
        self.shared
            .held()
            .values()
            .map(|a| a.until)
            .max()
            .unwrap_or_else(Instant::now)
    }

    // Only a running handler can extend the initial shutdown deadline.
    pub fn running_until(&self) -> Option<Instant> {
        let now = Instant::now();
        self.shared
            .held()
            .values()
            .filter(|a| a.until > now && a.signals.running.load(Ordering::Relaxed))
            .map(|a| a.until)
            .max()
    }

    pub fn settled(&self, lease: &Lease) {
        self.shared.held().remove(lease);
        self.shared.changed.notify_one();
    }
}
