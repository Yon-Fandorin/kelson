//! Owned requests let a writer retry a rolled-back batch without calling the handler again.
//! One scheduler polls the stores independently. Stores retry transient errors internally
//! or return blocked outcomes to the scheduler. An error stops the worker.

use std::{
    any::TypeId,
    fmt,
    future::ready,
    num::NonZeroU64,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant, SystemTime},
};

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    CancelDecision, CommandId, Delivery, ErrorRecord, History, MessageKind, Meta, Ordering, Queue,
    Result, Status,
};

pub const LOCK_WAIT: Duration = Duration::from_secs(5);

pub trait Store: Send + Sync + 'static {
    // Wake this store's waiter after new work becomes available, including follow-ups.
    fn changed(&self) -> &Notify;

    // A handoff from memory owns the submission until it settles, even if its worker stops.
    fn submit(&self, request: Submit) -> impl Future<Output = Result<Accepted>> + Send + 'static;

    // Each slot carries its route index. Claims across all routes share the total limit.
    // Expiry applies even to routes with no free slots or no registered handler.
    // Until the caller receives the batch, the store must release any abandoned leases,
    // including those in a reply channel whose receiver disappears.
    fn claim(&self, slots: Vec<Slots>, total: usize) -> impl Future<Output = Result<Batch>> + Send;

    // Replies follow input order. Losing one lease does not invalidate the other results.
    fn finish(&self, results: Vec<Finish>) -> impl Future<Output = Result<Vec<Commit>>> + Send;

    // A store that defers results can wait longer for their locks in a separate batch.
    #[cfg(feature = "postgres")]
    fn finish_deferred(
        &self,
        results: Vec<Finish>,
    ) -> impl Future<Output = Result<Vec<Commit>>> + Send {
        self.finish(results)
    }

    // Drop returns the lease without waiting. A release counts as neither an attempt nor
    // an interruption and must take effect before later requests on the same store.
    fn release(&self, lease: Lease);

    // Shutdown waits for queued releases as well as acknowledged results.
    fn flush(&self) -> impl Future<Output = Result<()>> + Send {
        ready(Ok(()))
    }

    // A missing command returns None so the dispatcher can check the other store.
    // A running command receives a request even if its wall deadline has elapsed.
    fn cancel(&self, id: CommandId) -> impl Future<Output = Result<Option<CancelDecision>>> + Send;

    // Include upcoming expirations even when no slot is available.
    fn next_ready(&self, free: Vec<Slots>) -> impl Future<Output = Result<Option<ReadyAt>>> + Send;
}

// The original of one message, as senders stage it and stores keep it.
#[derive(Clone)]
pub struct Entry {
    pub meta: Meta,
    pub kind: MessageKind,
    pub message_type: Option<TypeId>,
    pub queue: Option<Queue>,
    pub history: Option<History>,
    // PostgreSQL can resolve a command without a local handler at admission.
    pub target: Option<String>,
    pub visible_at: Option<ReadyAt>,
    pub expires_at: Option<SystemTime>,
    pub body: Arc<[u8]>,
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("meta", &self.meta)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub enum Submit {
    New {
        messages: Vec<Entry>,
        // A submission key applies to a single command, before the capacity check.
        once: Option<SubmissionKey>,
        max_outstanding: Option<NonZeroU64>,
    },
    // Outputs from a memory handler can still enter the journal under disk pressure.
    FollowUp(Vec<Entry>),
}

#[derive(Clone, Debug)]
pub struct SubmissionKey {
    pub scope: String,
    pub key: String,
    pub fingerprint: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug)]
pub struct ReadyAt {
    pub wall: SystemTime,
    // The memory store wakes on whichever clock reaches its deadline first.
    pub monotonic: Option<Instant>,
}

#[derive(Debug)]
pub enum Accepted {
    Inserted(Vec<Stored>),
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    Existing(CommandId),
}

#[derive(Debug)]
pub struct Stored {
    pub id: Uuid,
    pub seq: u64,
}

#[derive(Clone, Debug)]
pub struct Registration {
    pub kind: MessageKind,
    pub group: String,
    pub topic: &'static str,
    pub version: u32,
    pub ordering: Ordering,
}

#[derive(Clone, Debug)]
pub struct Slots {
    pub route: usize,
    pub kind: MessageKind,
    pub group: String,
    pub topic: &'static str,
    pub version: u32,
    pub available: usize,
}

impl Slots {
    pub fn matches(&self, group: &str, topic: &str, version: u32) -> bool {
        self.group == group && self.topic == topic && self.version == version
    }
}

#[derive(Default)]
pub struct Batch {
    pub claimed: Vec<Claim>,
    // Expiry reports are best effort, only for matching requested routes. The store
    // ends the other expired deliveries and logs them without interning unknown topics.
    pub expired: Vec<Delivery>,
}

pub struct Claim {
    pub route: usize,
    pub lease: Lease,
    // The store fills in the sequence and the current one-based attempt in the headers.
    pub message: Entry,
    pub interruptions: u32,
    pub signals: Option<Arc<LeaseSignals>>,
}

// Remote cancellation is cooperative. Losing a lease stops the attempt immediately.
#[derive(Default)]
pub struct LeaseSignals {
    pub cancel: CancellationToken,
    pub lost: CancellationToken,
    // A transaction can keep the task alive after the handler returns.
    pub running: AtomicBool,
}

// Only a live lease with this run number can commit, even if no later run has started.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Lease {
    pub group: String,
    pub seq: u64,
    pub run: u64,
}

#[derive(Clone, Debug)]
pub struct Finish {
    pub lease: Lease,
    // This applies even if the store converts a different outcome into a final failure.
    pub block_key: bool,
    pub outcome: Outcome,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Succeeded(Vec<Entry>),
    Retry {
        delay: Duration,
        error: Arc<ErrorRecord>,
    },
    Snoozed(Duration),
    Dead {
        error: Arc<ErrorRecord>,
    },
    Cancelled,
    Expired,
}

#[derive(Debug)]
pub enum Commit {
    // The scheduler keeps the lease and retries the result separately from new completions.
    #[cfg(feature = "postgres")]
    Deferred(Finish),
    // The stored status can differ from the proposed outcome, for example after expiry.
    Stored {
        status: Status,
        // Only the stored delivery knows which ordering policy applied at admission.
        blocks_key: bool,
        // A rejection or an oversized record can replace the handler's result.
        replacement: Option<Arc<ErrorRecord>>,
        outputs: Vec<Stored>,
    },
    // The store discarded the outcome and all its outputs.
    Lost,
}

#[cfg(test)]
pub mod tests;
