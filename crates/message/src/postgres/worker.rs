//! Runs the scheduler's store operations and settles batches under a shared lock wait budget.

use std::{
    mem,
    time::{Duration, SystemTime},
};

use tokio::{
    sync::{Notify, oneshot},
    time::Instant,
};

use super::{
    access::Access, attached::Attached, claim, error::state, finish, returns::Return, write::Policy,
};
use crate::{
    CancelDecision, CommandId, Error, Result,
    store::{Accepted, Batch, Commit, Finish, Lease, ReadyAt, Slots, Store, Submit},
};

impl Attached {
    async fn finish_batch(&self, results: Vec<Finish>, wait: Duration) -> Result<Vec<Commit>> {
        let worker = self.clone();

        tokio::spawn(async move {
            worker.flush().await?;
            // All results in this batch share one lock wait budget.
            let policy = Policy::Finish(Instant::now() + wait);
            let mut commits = Vec::with_capacity(results.len());
            for result in results {
                let reply = worker
                    .shared
                    .write(|| worker.store.worker(), policy, &result, finish::settle)
                    .await;
                if reply.as_ref().is_err_and(|e| state(e) == Some("55P03")) {
                    commits.push(Commit::Deferred(result));
                    continue;
                }

                worker.settled(&result.lease);
                let commit = reply?;
                result.record_outputs(&commit);
                commits.push(commit);
            }

            Ok(commits)
        })
        .await?
    }
}

impl Store for Attached {
    fn changed(&self) -> &Notify {
        &self.shared.changed
    }

    fn submit(&self, request: Submit) -> impl Future<Output = Result<Accepted>> + Send + 'static {
        let journal = self.clone();

        async move {
            Access::new(&journal, Instant::now())
                .submit(None, request, || Ok(()))
                .await
        }
    }

    async fn claim(&self, slots: Vec<Slots>, total: usize) -> Result<Batch> {
        let worker = self.clone();
        let mut receipt = tokio::spawn(async move { worker.receive(slots, total).await }).await??;

        Ok(mem::take(&mut receipt.batch))
    }

    async fn finish(&self, results: Vec<Finish>) -> Result<Vec<Commit>> {
        self.finish_batch(results, Duration::from_millis(100)).await
    }

    async fn finish_deferred(&self, results: Vec<Finish>) -> Result<Vec<Commit>> {
        self.finish_batch(results, Duration::from_secs(1)).await
    }

    fn release(&self, lease: Lease) {
        self.shared.held().remove(&lease);
        let _ = self.returns().send(Return::Lease(lease));
    }

    async fn flush(&self) -> Result<()> {
        let Some(returns) = self.returns.get() else {
            return Ok(());
        };

        let (tx, rx) = oneshot::channel();
        returns
            .send(Return::Flush(tx))
            .map_err(|_| Error::msg("journal release task stopped"))?;

        Ok(rx.await?)
    }

    async fn cancel(&self, id: CommandId) -> Result<Option<CancelDecision>> {
        Access::new(self, Instant::now()).cancel(id, |_| {}).await
    }

    async fn next_ready(&self, free: Vec<Slots>) -> Result<Option<ReadyAt>> {
        self.flush().await?;
        let worker = self.clone();
        let remaining = tokio::spawn(async move {
            worker
                .shared
                .write(
                    || worker.store.worker(),
                    Policy::Worker(None),
                    free.as_slice(),
                    claim::next_ready,
                )
                .await
        })
        .await??;

        let local = self
            .shared
            .wall
            .get()
            .map_or_else(SystemTime::now, |clock| clock.wall_time());
        #[cfg(test)]
        let local = self
            .shared
            .clock
            .get()
            .map_or(local, crate::Clock::wall_time);

        Ok(remaining.map(|delay| ReadyAt {
            wall: local + delay,
            monotonic: None,
        }))
    }
}

#[cfg(test)]
mod tests;
