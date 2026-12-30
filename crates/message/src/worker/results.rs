//! Batches finished attempts and retries deferred writes in order.

use std::{
    mem,
    pin::Pin,
    sync::{Arc, atomic::Ordering},
    task::{Context, Poll},
};

use futures_util::{Stream, future::BoxFuture, stream::FuturesUnordered};
#[cfg(feature = "postgres")]
use tracing::warn;

use super::{attempt, committed, lease::Held, schedule::Schedule, settings::Settings};
use crate::{
    Delivery, Error, Queue, Result, Retry,
    store::{Accepted, Commit, Entry, Finish, Outcome, Store, Submit},
};

type Writing<'a, S> = BoxFuture<'a, Result<(Vec<Sent<S>>, Vec<Commit>)>>;

pub struct Results<'a, S: Store> {
    worker: &'a Settings,
    store: &'a Arc<S>,
    queue: Queue,
    pending: Vec<(Sent<S>, Outcome)>,
    writing: FuturesUnordered<Writing<'a, S>>,
    #[cfg(feature = "postgres")]
    deferred: Vec<(Sent<S>, Finish)>,
    #[cfg(feature = "postgres")]
    retrying: Option<Writing<'a, S>>,
}

pub struct Sent<S: Store> {
    pub held: Held<S>,
    pub delivery: Delivery,
    pub outputs: Vec<Entry>,
}

impl<'a, S: Store> Results<'a, S> {
    pub fn new(worker: &'a Settings, store: &'a Arc<S>, queue: Queue) -> Self {
        Self {
            worker,
            store,
            queue,
            pending: Vec::new(),
            writing: FuturesUnordered::new(),
            #[cfg(feature = "postgres")]
            deferred: Vec::new(),
            #[cfg(feature = "postgres")]
            retrying: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        #[cfg(feature = "postgres")]
        if self.retrying.is_some() || !self.deferred.is_empty() {
            return false;
        }

        self.pending.is_empty() && self.writing.is_empty()
    }

    pub fn push(&mut self, item: Sent<S>, outcome: Outcome) {
        self.pending.push((item, outcome));
    }

    pub fn poll(
        &mut self,
        cx: &mut Context<'_>,
        progressed: bool,
        state: &mut Schedule<'_, impl Store>,
    ) -> Result<bool> {
        let mut settled = false;
        while let Poll::Ready(Some(result)) = Pin::new(&mut self.writing).poll_next(cx) {
            let (sent, commits) = result?;
            settled |= self.record(sent.into_iter().zip(commits), state)?;
        }

        if !self.pending.is_empty() && (self.queue == Queue::Memory || self.writing.is_empty()) {
            self.finish(state);
            if !progressed && !settled {
                // The previous batch may have deferred every result.
                cx.waker().wake_by_ref();
            }
        }

        #[cfg(feature = "postgres")]
        {
            settled |= self.retry_deferred(cx, state)?;
        }

        Ok(settled)
    }

    pub fn record(
        &mut self,
        batch: impl IntoIterator<Item = (Sent<S>, Commit)>,
        state: &mut Schedule<'_, impl Store>,
    ) -> Result<bool> {
        let mut settled = false;
        for (mut sent, commit) in batch {
            #[cfg(feature = "postgres")]
            if let Commit::Deferred(result) = commit {
                self.deferred.push((sent, result));
                continue;
            }

            settled = true;
            sent.held.committed = true;
            committed::stored(self.worker, sent, commit, state)?;
        }

        if settled {
            state.commits += 1;
        }

        Ok(settled)
    }

    #[cfg(feature = "postgres")]
    pub fn detach_writes(&mut self) {
        // A handoff from memory already owns the job and continues in its own task.
        if !self.writing.is_empty() {
            warn!(
                pending = self.writing.len(),
                "stopped waiting for durable follow-ups from memory during shutdown"
            );
            self.writing.clear();
        }
    }

    #[cfg(feature = "postgres")]
    pub fn clear(&mut self) {
        self.pending.clear();
        self.writing.clear();
        self.deferred.clear();
        self.retrying = None;
    }

    fn finish(&mut self, state: &Schedule<'_, impl Store>) {
        let mut batch = Vec::new();
        let mut sent = Vec::new();
        for (mut item, outcome) in mem::take(&mut self.pending) {
            let policy = self.worker.dispatch.routes[item.held.route].policy;
            let mut finish = attempt::finish(&item.held.lease, policy, outcome);
            if self.queue == Queue::Memory
                && let Some(journal) = state.journal
                && let Outcome::Succeeded(messages) = &mut finish.outcome
            {
                if messages.is_empty() {
                    *messages = mem::take(&mut item.outputs);
                } else if self.worker.dispatch.memory.begin_forward(&finish.lease) {
                    let submit = journal.submit(Submit::FollowUp(mem::take(messages)));
                    self.forward(item, finish, submit);
                    continue;
                } else {
                    finish.outcome = Outcome::Expired;
                }
            }

            batch.push(finish);
            sent.push(item);
        }

        if !batch.is_empty() {
            let store = self.store;
            self.writing.push(Box::pin(
                async move { Ok((sent, store.finish(batch).await?)) },
            ));
        }
    }

    #[cfg(feature = "postgres")]
    fn retry_deferred(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut Schedule<'_, impl Store>,
    ) -> Result<bool> {
        let mut progress = false;
        if let Some(write) = &mut self.retrying {
            let Poll::Ready(result) = write.as_mut().poll(cx) else {
                return Ok(false);
            };

            self.retrying = None;
            let (sent, commits) = result?;
            let head_blocked = matches!(commits.first(), Some(Commit::Deferred(_)));
            // Newly blocked keys join behind those still waiting from the previous round.
            let newcomers = mem::take(&mut self.deferred);
            progress = self.record(sent.into_iter().zip(commits), state)?;
            self.deferred.extend(newcomers);
            if head_blocked {
                // It used up the shared lock wait, so let another key go first.
                self.deferred.rotate_left(1);
            }
        }

        if !self.deferred.is_empty() {
            let (sent, batch) = mem::take(&mut self.deferred).into_iter().unzip();
            let store = self.store;
            self.retrying = Some(Box::pin(async move {
                Ok((sent, store.finish_deferred(batch).await?))
            }));

            // Poll the new write without counting a retry as shutdown progress.
            cx.waker().wake_by_ref();
        }

        Ok(progress)
    }

    // The detached task keeps its route slot and the memory lease until the writer replies.
    fn forward(
        &self,
        mut item: Sent<S>,
        mut finish: Finish,
        submit: impl Future<Output = Result<Accepted>> + Send + 'static,
    ) {
        let app = self.worker.dispatch.clone();
        let route = item.held.route;
        app.routes[route].forwarding.fetch_add(1, Ordering::Relaxed);
        let local = mem::take(&mut item.outputs);
        let task = tokio::spawn(async move {
            let error = submit.await.err().map(|e| Arc::new(e.to_record()));
            finish.outcome = match &error {
                Some(error) => Outcome::Dead {
                    error: error.clone(),
                },
                None => Outcome::Succeeded(local),
            };

            app.routes[route].forwarding.fetch_sub(1, Ordering::Relaxed);

            Ok::<_, Error>((app.memory.finish(vec![finish]).await?, error))
        });

        self.writing.push(Box::pin(async move {
            let (commits, error) = task.await??;
            item.delivery.retry = error.as_ref().map(|_| Retry::Never);
            item.delivery.error = error;

            Ok((vec![item], commits))
        }));
    }
}
