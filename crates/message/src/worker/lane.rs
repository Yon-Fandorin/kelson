//! Store calls remain pending while the scheduler services the other queue.

#[cfg(feature = "postgres")]
use std::mem;
use std::{
    collections::VecDeque,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use futures_util::future::BoxFuture;
use tokio::{
    sync::{MutexGuard, futures::Notified},
    task::JoinSet,
};

use super::{
    attempt::{self, Attempt},
    lease::{Held, Signals},
    results::{Results, Sent},
    schedule::Schedule,
    settings::Settings,
    slots::Scan,
};
use crate::{
    Error, Queue, Result, history,
    store::{Batch, Claim, Store},
};

type Incoming<'a> = BoxFuture<'a, Result<(Batch, MutexGuard<'a, ()>)>>;

pub struct Lane<'a, S: Store> {
    worker: &'a Settings,
    store: &'a Arc<S>,
    queue: Queue,
    signals: &'a Arc<Signals>,
    scan: Scan,
    checked: usize,
    changed: Pin<Box<Notified<'a>>>,
    timer: Option<BoxFuture<'a, Result<()>>>,
    incoming: Option<Incoming<'a>>,
    ready: VecDeque<(Held<S>, Claim)>,
    tasks: JoinSet<(Held<S>, Option<Attempt>)>,
    pub results: Results<'a, S>,
}

impl<'a, S: Store> Lane<'a, S> {
    pub fn new(
        worker: &'a Settings,
        store: &'a Arc<S>,
        queue: Queue,
        signals: &'a Arc<Signals>,
    ) -> Self {
        Self {
            worker,
            store,
            queue,
            signals,
            scan: Scan::NEW,
            checked: 0,
            changed: Box::pin(store.changed().notified()),
            timer: None,
            incoming: None,
            ready: VecDeque::new(),
            tasks: JoinSet::new(),
            results: Results::new(worker, store, queue),
        }
    }

    pub fn idle(&self) -> bool {
        self.tasks.is_empty()
            && self.ready.is_empty()
            && self.results.is_empty()
            && self.incoming.is_none()
    }

    #[cfg(feature = "postgres")]
    pub fn stop_claim(&mut self) {
        self.incoming = None;
        self.ready.clear();
    }

    #[cfg(feature = "postgres")]
    pub fn stop_results(&mut self) -> BoxFuture<'static, ()> {
        let mut tasks = mem::take(&mut self.tasks);
        tasks.abort_all();
        self.results.clear();

        // Dropping each task's Held queues its lease for return before the final flush.
        Box::pin(async move { while tasks.join_next().await.is_some() {} })
    }

    // Drain needs an empty response from each store after the last write.
    pub fn stale(&mut self, commits: usize) -> bool {
        if self.checked == commits {
            return false;
        }

        self.scan.reset();

        true
    }

    pub fn step(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut Schedule<'_, impl Store>,
    ) -> Result<bool> {
        let mut released = false;
        while let Poll::Ready(Some(result)) = self.tasks.poll_join_next(cx) {
            let (held, attempt) = result.map_err(Error::msg)?;
            state.capacity.end(held.route);
            released = true;
            let Some(attempt) = attempt else {
                continue;
            };

            let item = Sent {
                held,
                delivery: attempt.delivery,
                outputs: attempt.after_commit,
            };
            #[cfg(feature = "postgres")]
            if let Some(commit) = attempt.commit {
                if self.results.record([(item, *commit)], state)? {
                    self.scan.reset();
                }

                continue;
            }

            self.results.push(item, attempt.outcome);
        }

        let written = self.results.poll(cx, released, state)?;
        if written {
            self.scan.reset();
        }

        // The other queue already checked capacity before this slot became free.
        if released && state.journal.is_some() && state.turn != self.queue && !state.closing() {
            return Ok(true);
        }

        let progress = released || written;

        if self.incoming.is_some() {
            return Ok(self.receive(cx, state)? || progress);
        }

        if state.closing() {
            self.ready.clear();

            return Ok(progress);
        }

        if self.start(state) {
            return Ok(true);
        }

        if self.changed.as_mut().poll(cx).is_ready() {
            self.changed = Box::pin(self.store.changed().notified());
            self.scan.reset();
        }

        let routes = &self.worker.dispatch.routes;
        let waiting = !self.ready.is_empty();
        let Some(slots) = self.scan.offer(routes, &state.capacity, waiting) else {
            return Ok(progress || self.wait(cx, state)?);
        };

        self.timer = None;
        self.checked = state.commits;
        let store = self.store;
        let signals = self.signals;
        let total = state.capacity.remaining;
        let stop = state.stop.clone();
        self.incoming = Some(Box::pin(async move {
            let guard = signals.admission.lock().await;
            if stop.is_cancelled() {
                return Ok((Batch::default(), guard));
            }

            Ok((store.claim(slots, total).await?, guard))
        }));

        Ok(self.receive(cx, state)? || progress)
    }

    fn wait(&mut self, cx: &mut Context<'_>, state: &Schedule<'_, impl Store>) -> Result<bool> {
        let worker = self.worker;
        let store = self.store;
        let timer = self.timer.get_or_insert_with(|| {
            let free = state
                .capacity
                .slots(&worker.dispatch.routes, !self.ready.is_empty());

            Box::pin(async move {
                worker.wait(store.next_ready(free).await?).await;

                Ok(())
            })
        });
        let Poll::Ready(result) = timer.as_mut().poll(cx) else {
            return Ok(false);
        };

        result?;
        self.timer = None;
        self.scan.reset();

        Ok(true)
    }

    fn receive(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut Schedule<'_, impl Store>,
    ) -> Result<bool> {
        let Some(request) = &mut self.incoming else {
            return Ok(false);
        };

        let Poll::Ready(result) = request.as_mut().poll(cx) else {
            return Ok(false);
        };

        self.incoming = None;
        let (batch, guard) = result?;
        history::record_attempts(&self.worker.dispatch.history, &batch.expired);
        if let Some(report) = &mut state.report {
            report.extend(batch.expired);
        }

        for claim in batch.claimed {
            self.scan.cursor = (claim.route + 1) % self.worker.dispatch.routes.len();
            let held = Held::new(self.store.clone(), self.signals.clone(), &claim);
            self.ready.push_back((held, claim));
        }

        drop(guard);
        self.start(state);

        Ok(true)
    }

    fn start(&mut self, state: &mut Schedule<'_, impl Store>) -> bool {
        let mut started = false;
        for _ in 0..self.ready.len() {
            if state.closing() {
                self.ready.clear();
                break;
            }

            let Some((held, claim)) = self.ready.pop_front() else {
                break;
            };

            if claim
                .signals
                .as_ref()
                .is_some_and(|s| s.lost.is_cancelled())
            {
                continue;
            }

            let app = &self.worker.dispatch;
            let route = held.route;
            if state.capacity.available(&app.routes[route]) == 0 {
                self.ready.push_back((held, claim));
                continue;
            }

            state.capacity.start(route);
            let app = app.clone();
            let queue = self.queue;
            let journal = state.journal.is_some();
            self.tasks.spawn(async move {
                let held = held;
                let attempt = attempt::run(
                    &app,
                    &app.routes[route],
                    queue,
                    journal,
                    claim,
                    held.cancel.clone(),
                )
                .await;

                (held, attempt)
            });
            started = true;
            state.turn = match queue {
                Queue::Memory => Queue::Journal,
                Queue::Journal => Queue::Memory,
            };
        }

        started
    }
}
