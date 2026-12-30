use kelson_lifecycle::{DrainOutcome, Lifecycle, Permit, Shutdown, SystemClock, TimeOverflow};

use super::{
    super::{context::Parts, error::RunError},
    budget::Budget,
    discard::discard,
    outcome::Outcome,
    plan::{Task, Worker},
    task::Tasks,
};
use crate::shutdown::Control;

pub async fn run_prepared_service(
    mut lifecycle: Lifecycle,
    parts: Parts,
    prepare: Task<Worker>,
    mut tasks: Tasks,
    control: &Control,
) -> Budget {
    let context = parts.clone().into_context();
    let preparation = tasks.start(async move { prepare(context).await.map(Some) });
    let result = tokio::select! {
        biased;
        () = control.requested() => Ok(None),
        result = tasks.wait(preparation) => result,
    };

    let result = match result {
        Ok(Some(worker)) if let Some(permit) = control.open(&mut lifecycle) => {
            return run_service(lifecycle, parts, Some((worker, permit)), tasks, control).await;
        },
        result => result,
    };

    control.handle.request_shutdown();
    let drain = lifecycle.quiesce();
    tasks.close(&parts.handle);
    let mut budget = Budget::new(control, result.map(discard));
    tasks.reap(&mut budget, Some(preparation)).await;
    drop(drain);
    discard(parts);

    budget
}

pub async fn run_service(
    lifecycle: Lifecycle,
    parts: Parts,
    worker: Option<(Worker, Permit)>,
    mut tasks: Tasks,
    control: &Control,
) -> Budget {
    let shutdown = parts.state.shutdown;
    let outcome = if let Some((worker, permit)) = worker {
        let root = tasks.start(async move {
            let _permit = permit;

            worker(parts.into_context()).await.map(|()| None)
        });

        tokio::select! {
            biased;
            result = tasks.wait(root) => {
                control.handle.request_shutdown();

                result.map(discard)
            },
            () = control.requested() => Ok(()),
        }
    } else {
        control.requested().await;

        Ok(())
    };

    let mut budget = Budget::new(control, outcome);
    tasks.close(&lifecycle.handle());

    {
        let drain = lifecycle.shutdown(&SystemClock, shutdown);
        tokio::pin!(drain);
        loop {
            tokio::select! {
                biased;
                Some(result) = tasks.join_next(None) => budget.record(result),
                result = budget.wait(&mut drain) => {
                    if let Some(result) = result {
                        budget.record(drain_result(result, shutdown));
                    }

                    break;
                },
            }
        }
    }

    tasks.reap(&mut budget, None).await;

    budget
}

// The event and its `event_name` field report a drain that timed out with work
// still in flight. Exhausting the total shutdown budget logs nothing.
const DEADLINE_ELAPSED: &str = "kelson.shutdown.deadline_elapsed";

fn drain_result(result: Result<DrainOutcome, TimeOverflow>, shutdown: Shutdown) -> Outcome {
    let in_flight = match result? {
        DrainOutcome::Drained => return Ok(()),
        DrainOutcome::TimedOut { in_flight } => Some(in_flight),
        // `DrainOutcome` is non-exhaustive. Report an outcome added later
        // as an overrun without a count.
        _ => None,
    };

    // Log the shutdown deadline overrun as a structured event while
    // telemetry still runs.
    tracing::error!(
        name: DEADLINE_ELAPSED,
        target: "kelson::app",
        event_name = DEADLINE_ELAPSED,
        timeout_ms = u64::try_from(shutdown.timeout.as_millis()).unwrap_or(u64::MAX),
        in_flight,
        "shutdown deadline elapsed; work still running is cut off"
    );

    Err(RunError::TimedOut)
}

#[cfg(test)]
mod tests;
