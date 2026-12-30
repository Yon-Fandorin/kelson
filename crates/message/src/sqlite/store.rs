//! The public handle to the writer thread and its use as a queue store.

use std::{
    borrow::Borrow,
    fmt,
    path::Path,
    sync::{Arc, Mutex, Weak, mpsc::Sender},
    time::{Duration, SystemTime},
};
#[cfg(test)]
use std::{sync::atomic::AtomicBool, thread};

use tokio::{sync::Notify, task::yield_now, time};

use super::{
    access::Access,
    error::{locked, refused},
    journal::{Clock, Journal},
    launch::launch,
    receipt,
    request::{Policy, Request},
    retention::Sweep,
};
use crate::{
    CancelDecision, CommandId, Result, Retention,
    journal::bytes,
    store::{Accepted, Batch, Commit, Finish, Lease, Outcome, ReadyAt, Slots, Store, Submit},
};

/// A cloneable handle to the exclusive writer for one journal directory.
/// Attach it with `app.journal(SqliteStore::open(dir).await?)?`.
#[derive(Clone)]
pub struct SqliteStore {
    tx: Sender<Request>,
    owner: Arc<Mutex<Weak<SqliteStore>>>,
    #[cfg(test)]
    thread: Arc<thread::JoinHandle<()>>,
    changed: Arc<Notify>,
    #[cfg(test)]
    low_space: Arc<AtomicBool>,
}

pub fn access(store: &SqliteStore, started: time::Instant) -> Access<'_> {
    Access::new(&store.tx, started)
}

pub fn own(store: SqliteStore) -> Result<Arc<SqliteStore>> {
    let store = Arc::new(store);
    let mut owner = store.owner.lock().unwrap_or_else(|e| e.into_inner());
    if owner.upgrade().is_some() {
        return Err(refused(
            "journal already attached, clone the same Dispatcher to share it",
        ));
    }

    *owner = Arc::downgrade(&store);
    drop(owner);

    Ok(store)
}

impl SqliteStore {
    /// Opens or creates a journal, as in `SqliteStore::open("state/jobs").await?`.
    ///
    /// New submissions pause below one GiB or five percent of the volume, whichever is
    /// smaller. See [`crate::SqliteOptions::min_free_bytes`] to change the threshold.
    /// On Unix, creating directories requires read access to their parents so the writer
    /// can sync each new directory entry.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory is busy, unsafe, inaccessible or in an incompatible
    /// format.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        connect(path.as_ref(), true, Arc::new(SystemTime::now), None).await
    }

    /// Requires a previously initialized journal with `SqliteStore::open_existing(dir).await?`.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing journal or any error of [`Self::open`].
    pub async fn open_existing(path: impl AsRef<Path>) -> Result<Self> {
        connect(path.as_ref(), false, Arc::new(SystemTime::now), None).await
    }

    async fn prune(&self, retention: Retention) -> Result<Sweep> {
        Request::send(
            self.tx.clone(),
            retention,
            Journal::prune,
            0,
            Policy::Prune,
            |_, value| value,
        )
        .await?
    }

    async fn call<A: ?Sized + 'static, O: Send + 'static>(
        &self,
        input: impl Borrow<A> + Send + 'static,
        operation: fn(&Journal, &A) -> Result<O>,
    ) -> Result<O> {
        Request::send(
            self.tx.clone(),
            input,
            operation,
            0,
            Policy::Wait,
            |_, value| value,
        )
        .await?
    }
}

pub async fn connect(
    path: &Path,
    create: bool,
    clock: Clock,
    minimum: Option<u64>,
) -> Result<SqliteStore> {
    let started = launch(path, create, clock, minimum).await?;

    Ok(SqliteStore {
        tx: started.tx,
        owner: Arc::default(),
        #[cfg(test)]
        thread: started.thread,
        changed: started.changed,
        #[cfg(test)]
        low_space: started.low_space,
    })
}

#[cfg(test)]
pub async fn open_with_clock(path: &Path, create: bool, clock: Clock) -> Result<SqliteStore> {
    connect(path, create, clock, None).await
}

impl fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteStore").finish_non_exhaustive()
    }
}

pub async fn prune(store: &SqliteStore, retention: Retention) -> Result<()> {
    loop {
        let sweep = store.prune(retention).await?;
        tracing::debug!(removed = sweep.removed, "pruned journal originals");
        if !sweep.more {
            break;
        }

        yield_now().await;
    }

    reclaim(store).await
}

// The caller retries, so that dropping this future leaves the writer free to stop.
async fn reclaim(store: &SqliteStore) -> Result<()> {
    loop {
        let reclaimed = Request::send(
            store.tx.clone(),
            (),
            Journal::reclaim,
            0,
            Policy::Reclaim,
            |_, more| more,
        )
        .await?;

        match reclaimed {
            Ok(true) => yield_now().await,
            Ok(false) => return Ok(()),
            Err(error) if locked(&error) => time::sleep(Duration::from_millis(100)).await,
            Err(error) => {
                tracing::warn!(%error, "could not return free journal pages to disk");

                return Ok(());
            },
        }
    }
}

impl Store for SqliteStore {
    fn changed(&self) -> &Notify {
        &self.changed
    }

    fn submit(&self, request: Submit) -> impl Future<Output = Result<Accepted>> + Send + 'static {
        let store = self.clone();

        async move {
            access(&store, time::Instant::now())
                .submit(None, request, || Ok(()))
                .await
        }
    }

    async fn claim(&self, slots: Vec<Slots>, total: usize) -> Result<Batch> {
        receipt::claim(self.tx.clone(), slots, total).await
    }

    async fn finish(&self, results: Vec<Finish>) -> Result<Vec<Commit>> {
        let bytes = results
            .iter()
            .map(|item| match &item.outcome {
                Outcome::Succeeded(messages) => bytes(messages),
                Outcome::Retry { error, .. } | Outcome::Dead { error, .. } => {
                    serde_json::to_vec(error.as_ref()).map_or(0, |v| v.len())
                },
                _ => 0,
            })
            .sum();

        Request::send(
            self.tx.clone(),
            results,
            Journal::finish,
            bytes,
            Policy::Wait,
            |batch, commits| {
                for (result, commit) in batch.iter().zip(&commits) {
                    result.record_outputs(commit);
                }

                commits
            },
        )
        .await?
    }

    fn release(&self, lease: Lease) {
        receipt::release(self.tx.clone(), lease);
    }

    async fn flush(&self) -> Result<()> {
        self.call((), |_, ()| Ok(())).await
    }

    async fn cancel(&self, id: CommandId) -> Result<Option<CancelDecision>> {
        access(self, time::Instant::now()).cancel(id, |_| {}).await
    }

    async fn next_ready(&self, slots: Vec<Slots>) -> Result<Option<ReadyAt>> {
        self.call(slots, Journal::next_ready).await
    }
}

#[cfg(test)]
mod tests;
