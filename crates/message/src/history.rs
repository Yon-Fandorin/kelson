//! Optional observation of committed messages and attempts.

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use crate::{Delivery, Envelope, Queue, store::Entry};

/// An unbounded test log shared by a dispatcher and its clones.
/// Enable it before registration ends with `let log = app.record_history()?;`.
///
/// ```compile_fail
/// let log = kelson_message::History::default();
/// ```
#[derive(Clone)]
pub struct History(Arc<Mutex<Records>>);

impl History {
    fn records(&self) -> MutexGuard<'_, Records> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns committed messages from both queues, including events with no subscribers.
    /// Use `log.entries()[0].decode::<BuildReport>()?` to inspect the first body.
    pub fn entries(&self) -> Vec<Envelope> {
        self.records().entries.clone()
    }

    /// Returns attempt outcomes, including failures followed by successful retries.
    /// Use `log.deliveries().len()` to count them across drains.
    pub fn deliveries(&self) -> Vec<Delivery> {
        self.records().deliveries.clone()
    }
}

impl fmt::Debug for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let records = self.records();

        f.debug_struct("History")
            .field("entries", &records.entries.len())
            .field("deliveries", &records.deliveries.len())
            .finish()
    }
}

#[derive(Default)]
struct Records {
    entries: Vec<Envelope>,
    deliveries: Vec<Delivery>,
}

pub fn new() -> History {
    History(Arc::default())
}

pub fn record_entry(mut message: Entry, queue: Queue, seq: u64) {
    if let Some(log) = message.history.take() {
        message.queue = Some(queue);
        message.meta.seq = Some(seq);
        log.records().entries.push(message.to_envelope());
    }
}

pub fn record_attempts(log: &Option<History>, items: &[Delivery]) {
    if let Some(log) = log {
        log.records().deliveries.extend_from_slice(items);
    }
}
