//! A blocked reply represents the interval between a writer commit and its receiver waking up.

use std::{
    future::ready,
    mem,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use futures_util::future::Either;
use tokio::sync::Notify;

use crate::{
    CancelDecision, CommandId, Error, Kind, Result,
    dispatch::Dispatch,
    memory::Memory,
    store::{Accepted, Batch, Commit, Finish, Lease, Outcome, ReadyAt, Slots, Store, Submit},
};

#[derive(Default)]
pub struct Gate {
    blocked: AtomicBool,
    pub calls: AtomicUsize,
    pub entered: Notify,
    pub resume: Notify,
}

impl Gate {
    pub fn block(&self) {
        self.blocked.store(true, Ordering::Relaxed);
    }

    pub async fn pass(&self) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.blocked.swap(false, Ordering::Relaxed) {
            self.entered.notify_one();
            self.resume.notified().await;
        }
    }
}

pub struct Delayed {
    pub inner: Memory,
    pub claim: Gate,
    pub finish: Gate,
    pub flush: Gate,
    pub cancel: Gate,
    pub reject_outputs: bool,
}

impl Delayed {
    pub fn new(app: &Dispatch) -> Arc<Self> {
        Arc::new(Self {
            inner: Memory::new(
                app.clock.clone(),
                app.routes.iter().map(|r| r.registration()),
            ),
            claim: Gate::default(),
            finish: Gate::default(),
            flush: Gate::default(),
            cancel: Gate::default(),
            reject_outputs: false,
        })
    }
}

struct Reply<'a> {
    store: &'a Memory,
    batch: Batch,
}

impl Drop for Reply<'_> {
    fn drop(&mut self) {
        for job in self.batch.claimed.drain(..) {
            self.store.release(job.lease);
        }
    }
}

impl Store for Delayed {
    fn changed(&self) -> &Notify {
        self.inner.changed()
    }

    fn submit(&self, request: Submit) -> impl Future<Output = Result<Accepted>> + Send + 'static {
        if self.reject_outputs && matches!(request, Submit::FollowUp(_)) {
            return Either::Left(ready(Err(Error::from_kind(Kind::InvalidArgument))));
        }

        Either::Right(self.inner.submit(request))
    }

    async fn claim(&self, slots: Vec<Slots>, total: usize) -> Result<Batch> {
        let mut reply = Reply {
            store: &self.inner,
            batch: self.inner.claim(slots, total).await?,
        };
        self.claim.pass().await;

        Ok(mem::take(&mut reply.batch))
    }

    async fn finish(&self, mut results: Vec<Finish>) -> Result<Vec<Commit>> {
        self.finish.pass().await;
        if self.reject_outputs {
            for result in &mut results {
                result.outcome = Outcome::Dead {
                    error: Error::from_kind(Kind::Internal).to_record().into(),
                };
            }
        }

        self.inner.finish(results).await
    }

    async fn flush(&self) -> Result<()> {
        self.flush.pass().await;

        Ok(())
    }

    fn release(&self, lease: Lease) {
        self.inner.release(lease);
    }

    async fn cancel(&self, id: CommandId) -> Result<Option<CancelDecision>> {
        self.cancel.pass().await;

        self.inner.cancel(id).await
    }

    async fn next_ready(&self, slots: Vec<Slots>) -> Result<Option<ReadyAt>> {
        self.inner.next_ready(slots).await
    }
}
