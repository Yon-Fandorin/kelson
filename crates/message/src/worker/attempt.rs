//! Converts handler results, interruptions and transaction failures into delivery outcomes.

use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, atomic::Ordering},
};

use futures_util::FutureExt;
use tokio_util::sync::CancellationToken;

use super::{invoke::invoke, retry};
#[cfg(feature = "postgres")]
use crate::store::Commit;
use crate::{
    Delivery, DeliveryPolicy, Error, Kind, OnExhausted, Queue, Retry, Status,
    discard::discard,
    dispatch::{Dispatch, Output, Route},
    lifecycle::Phase,
    store::{Claim, Entry, Finish, Lease, Outcome},
};

pub struct Attempt {
    pub delivery: Delivery,
    pub outcome: Outcome,
    pub after_commit: Vec<Entry>,
    #[cfg(feature = "postgres")]
    pub commit: Option<Box<Commit>>,
}

pub fn finish(lease: &Lease, policy: DeliveryPolicy, outcome: Outcome) -> Finish {
    Finish {
        lease: lease.clone(),
        block_key: policy.on_exhausted == OnExhausted::Block,
        outcome,
    }
}

pub async fn run(
    dispatch: &Arc<Dispatch>,
    route: &Route,
    queue: Queue,
    journal: bool,
    claim: Claim,
    cancel: CancellationToken,
) -> Option<Attempt> {
    let policy = route.policy;
    let number = claim.message.meta.attempt;
    let mut retry = None;
    let mut after_commit = Vec::new();
    #[cfg(feature = "postgres")]
    let mut work = None;
    let attempt = async {
        if policy
            .max_interruptions
            .is_some_and(|limit| claim.interruptions >= limit.get())
        {
            let error =
                Error::from_kind(Kind::Internal).context("too many consecutive interruptions");
            retry = Some(Retry::Never);

            return Some(Outcome::Dead {
                error: error.to_record().into(),
            });
        }

        let clock = &dispatch.clock;
        let wall_expiry = claim.message.expires_at;
        let expiry = wall_expiry.and_then(|end| clock.deadline_at(end));
        let result = invoke(dispatch, route, queue, journal, &claim, &cancel, expiry)
            .await
            .transpose()?;

        if expiry.is_some_and(|at| at <= clock.now())
            || wall_expiry.is_some_and(|end| end <= clock.wall_time())
        {
            return Some(Outcome::Expired);
        }

        let cancelled = result
            .as_ref()
            .is_err_and(|err| err.kind() == Kind::Cancelled);
        if cancel.is_cancelled() && (queue == Queue::Memory || cancelled) {
            return Some(Outcome::Cancelled);
        }

        if cancelled
            && dispatch
                .lifecycle
                .as_ref()
                .is_some_and(|s| s.phase() == Phase::Stopped)
        {
            // The service stopped the handler. Return the lease without spending an attempt.
            return None;
        }

        Some(match result {
            Ok(Output {
                snooze: Some(delay),
                ..
            }) => Outcome::Snoozed(delay),
            Ok(output) => {
                #[cfg(feature = "postgres")]
                {
                    work = output.work;
                }

                after_commit = output.after_commit;

                Outcome::Succeeded(output.staged)
            },
            Err(error) => {
                let class = error.handler_retry();
                retry = Some(class);

                failure(policy, number, error, class)
            },
        })
    };

    if let Some(signals) = &claim.signals {
        signals.running.store(true, Ordering::Relaxed);
    }

    let outcome = AssertUnwindSafe(attempt)
        .catch_unwind()
        .await
        .unwrap_or_else(|payload| {
            discard(payload);
            retry = Some(Retry::Backoff);

            Some(failure(
                policy,
                number,
                Error::from_kind(Kind::Internal)
                    .context("handler panicked")
                    .arg("kelson_cause", "handler_panicked"),
                Retry::Backoff,
            ))
        });

    if let Some(signals) = &claim.signals {
        signals.running.store(false, Ordering::Relaxed);
    }

    let outcome = outcome?;

    // Never queue a live connection behind another handler waiting for a pool slot.
    #[cfg(feature = "postgres")]
    let (outcome, commit) = if let Some(work) = work {
        let result = finish(&claim.lease, policy, outcome);

        match work.finish(&result).await {
            Ok(Commit::Stored {
                replacement: Some(error),
                ..
            }) => {
                retry = Some(Retry::Never);

                (Outcome::Dead { error }, None)
            },
            Ok(Commit::Stored {
                status: Status::Cancelled,
                ..
            }) => (Outcome::Cancelled, None),
            Ok(Commit::Stored {
                status: Status::Expired,
                ..
            }) => (Outcome::Expired, None),
            Ok(commit) => (result.outcome, Some(Box::new(commit))),
            Err(error) => {
                let class = error.handler_retry();
                retry = Some(class);

                (failure(policy, number, error, class), None)
            },
        }
    } else {
        (outcome, None)
    };

    let (delay, error) = match &outcome {
        Outcome::Retry { delay, error } => (Some(*delay), Some(error.clone())),
        Outcome::Snoozed(delay) => (Some(*delay), None),
        Outcome::Dead { error } => (None, Some(error.clone())),
        _ => (None, None),
    };

    let delivery = Delivery {
        queue,
        meta: claim.message.meta,
        group: claim.lease.group,
        status: Status::Running,
        delay,
        retry,
        error,
    };

    Some(Attempt {
        delivery,
        outcome,
        after_commit,
        #[cfg(feature = "postgres")]
        commit,
    })
}

fn failure(policy: DeliveryPolicy, number: u32, error: Error, retry: Retry) -> Outcome {
    let error = Arc::new(error.to_record());

    match retry::delay(policy, number, retry) {
        Some(delay) => Outcome::Retry { delay, error },
        None => Outcome::Dead { error },
    }
}
