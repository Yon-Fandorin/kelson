use std::{collections::HashMap, error::Error as StdError, future, time::Duration};

use kelson_lifecycle::{Clock, Handle, Permit, SystemClock, TimeOverflow};
use tokio::{
    sync::mpsc,
    task::{self, Id, JoinSet},
};

use super::{
    super::{context::Background, error::RunError},
    budget::Budget,
    discard::discard,
    outcome::{Outcome, combine},
    plan::{TaskResult, Worker},
};

// Only preparation returns a worker. The main task and background tasks return no value.
pub struct Tasks {
    incoming: mpsc::UnboundedReceiver<Background>,
    running: JoinSet<TaskResult<Option<Worker>>>,
    background: HashMap<Id, (String, Option<Permit>)>,
}

impl Tasks {
    pub fn new() -> (mpsc::UnboundedSender<Background>, Self) {
        let (sender, incoming) = mpsc::unbounded_channel();

        (
            sender,
            Self {
                incoming,
                running: JoinSet::new(),
                background: HashMap::new(),
            },
        )
    }

    pub fn start(
        &mut self,
        task: impl Future<Output = TaskResult<Option<Worker>>> + Send + 'static,
    ) -> Id {
        self.running.spawn(task).id()
    }

    fn spawn(&mut self, (name, task): Background) {
        let id = self.start(async move { task.await.map(|()| None) });
        self.background.insert(id, (name, None));
    }

    // A successful background task leaves the main task running.
    pub async fn wait(&mut self, main: Id) -> Result<Option<Worker>, RunError> {
        loop {
            tokio::select! {
                biased;
                Some(joined) = self.running.join_next_with_id() => {
                    let (id, value) = self.finish(joined, None)?;
                    if id == main {
                        return Ok(value);
                    }
                },
                Some(task) = self.incoming.recv() => self.spawn(task),
            }
        }
    }

    pub fn close(&mut self, handle: &Handle) {
        self.incoming.close();
        // The main task can return in the same poll that queues a task.
        while let Ok(task) = self.incoming.try_recv() {
            self.spawn(task);
        }

        // Preparation cannot acquire permits. Count every remaining background
        // task just before the drain, while admission is still open.
        for (_, permit) in self.background.values_mut() {
            *permit = handle.try_admit();
        }
    }

    fn finish(
        &mut self,
        joined: Result<(Id, TaskResult<Option<Worker>>), task::JoinError>,
        aborted: Option<Id>,
    ) -> Result<(Id, Option<Worker>), RunError> {
        let (id, result) = match joined {
            Ok((id, result)) => (id, result.map_err(RunError::Task)),
            Err(error) if aborted == Some(error.id()) && error.is_cancelled() => {
                (error.id(), Ok(None))
            },
            Err(error) => (error.id(), Err(RunError::Join(error))),
        };

        if let Some((name, _)) = self.background.remove(&id)
            && let Err(failure) = &result
            && let Some(error) = failure.source()
        {
            tracing::error!(target: "kelson::app", task = %name, error, "background task failed");
        }

        result.map(|value| (id, value))
    }

    pub async fn join_next(&mut self, aborted: Option<Id>) -> Option<Outcome> {
        let joined = self.running.join_next_with_id().await?;

        Some(self.finish(joined, aborted).map(discard))
    }

    pub async fn reap(&mut self, budget: &mut Budget, preparation: Option<Id>) {
        let mut result = self.wait_for_tasks(budget, None).await;
        if !self.running.is_empty() {
            self.running.abort_all();
            result = combine(result, self.wait_for_tasks(budget, preparation).await);
            if !self.running.is_empty() {
                result = combine(result, Err(RunError::Unreaped));
            }
        }

        budget.record(result);
    }

    // All remaining tasks share one grace period. Only cancellation of a
    // preparation task that we aborted is expected.
    async fn wait_for_tasks(&mut self, budget: &mut Budget, aborted: Option<Id>) -> Outcome {
        const GRACE_PERIOD: Duration = Duration::from_secs(1);

        let shorter = budget.remaining(GRACE_PERIOD) < GRACE_PERIOD;
        let grace = async {
            if shorter {
                return future::pending().await;
            }

            let deadline = SystemClock
                .now()
                .checked_add(GRACE_PERIOD)
                .ok_or(TimeOverflow)?;
            SystemClock.sleep_until(deadline).await;

            Ok(())
        };

        tokio::pin!(grace);

        while !self.running.is_empty() {
            tokio::select! {
                biased;
                Some(result) = self.join_next(aborted) => budget.record(result),
                result = budget.wait(&mut grace) => return result.unwrap_or(Ok(())),
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests;
