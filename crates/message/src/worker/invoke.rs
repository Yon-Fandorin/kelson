//! Runs one handler call against its deadlines, cancellation, and lease.

use std::{
    future::{pending, poll_fn},
    sync::Arc,
    task::Poll,
    time::{Duration, Instant, SystemTime},
};

use kelson_time::Clock;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::{
    Error, Kind, Queue, Result,
    discard::discard,
    dispatch::{Dispatch, Output, Route},
    store::Claim,
};

const WALL_CLOCK_CHECK: Duration = Duration::from_secs(1);

pub async fn invoke(
    dispatch: &Arc<Dispatch>,
    route: &Route,
    queue: Queue,
    journal: bool,
    claim: &Claim,
    cancel: &CancellationToken,
    expiry: Option<Instant>,
) -> Result<Option<Output>> {
    let message = &claim.message;
    let clock = &dispatch.clock;
    let start = clock.now();
    let timeout = route
        .policy
        .attempt_timeout
        .and_then(|limit| start.checked_add(limit));
    let deadline = timeout.into_iter().chain(expiry).min();
    let warning = route
        .policy
        .warn_after
        .and_then(|delay| start.checked_add(delay));
    let mut call = route.invoke(dispatch, journal, message, cancel.clone(), deadline);
    let elapsed = || {
        deadline.is_some_and(|at| at <= clock.now())
            || message
                .expires_at
                .is_some_and(|end| end <= clock.wall_time())
    };

    let mut warned = false;

    loop {
        let result = tokio::select! {
            biased;
            () = async {
                match &claim.signals {
                    Some(signals) => signals.lost.cancelled().await,
                    None => pending().await,
                }
            } => {
                discard(call);

                return Ok(None);
            }
            result = poll_fn(|cx| {
                if elapsed() {
                    return Poll::Ready(Err(Error::from_kind(Kind::DeadlineExceeded)));
                }

                call.as_mut().poll(cx)
            }) => result,
            () = cancel.cancelled(), if queue == Queue::Memory => Err(Error::from_kind(Kind::Cancelled)),
            () = wait_for_deadline(clock.as_ref(), deadline, message.expires_at) => Err(Error::from_kind(Kind::DeadlineExceeded)),
            () = wait(clock.as_ref(), warning), if !warned => {
                warned = true;
                warn!(id = %message.meta.id, group = %route.slots.group, "slow message handler");
                continue;
            }
        };

        // A faulty destructor cannot turn a timeout or expiry into a new failure.
        discard(call);
        if elapsed() {
            return Err(Error::from_kind(Kind::DeadlineExceeded));
        }

        return result;
    }
}

async fn wait(clock: &dyn Clock, at: Option<Instant>) {
    match at {
        Some(at) => clock.sleep_until(at).await,
        None => pending().await,
    }
}

// A pending handler need not wake itself when the wall clock jumps forward.
async fn wait_for_deadline(
    clock: &dyn Clock,
    deadline: Option<Instant>,
    expires: Option<SystemTime>,
) {
    let Some(end) = expires else {
        return wait(clock, deadline).await;
    };

    loop {
        let left = end.duration_since(clock.wall_time()).unwrap_or_default();
        let mut delay = left.min(WALL_CLOCK_CHECK);
        if let Some(at) = deadline {
            delay = delay.min(at.saturating_duration_since(clock.now()));
        }

        if delay.is_zero() {
            return;
        }

        clock.sleep(delay).await;
    }
}
