use std::{future::poll_fn, panic::AssertUnwindSafe, task::Poll, time::Duration};

use axum::{extract::Request, middleware::Next, response::Response};
use futures_util::FutureExt;
use kelson_error::{Error, Kind, Result};
use kelson_lifecycle::Handle;

use super::{body::RequestBody, local_access::check_local, panic};
use crate::{
    http::{
        context::Admitted,
        deadline::{Deadline, timed_out},
        health::{self, Health},
    },
    unavailable,
};

// Time allowed for a request unless a `RequestTimeout` layer changes it.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

// Answers one request. Returns the outcome, and whether its response has to announce that
// the connection closes because of what is left of the request body.
pub async fn dispatch(
    lifecycle: Handle,
    local_only: bool,
    health: Health,
    mut request: Request,
    next: Next,
) -> (Result<Response>, bool) {
    if local_only {
        let Some(destination) = check_local(&request) else {
            return (Err(Error::from_kind(Kind::PermissionDenied)), false);
        };

        request.extensions_mut().insert(destination);
    }

    if let Health::Enabled(ready) = health
        && let Some(probe) = health::probe(&request, lifecycle.phase(), ready.as_ref())
    {
        return (Ok(probe), false);
    }

    let Some(permit) = lifecycle.try_admit() else {
        return (Err(unavailable::refused(lifecycle.phase())), false);
    };

    let deadline = Deadline::new(DEFAULT_TIMEOUT);
    request.extensions_mut().insert(Admitted {
        deadline: deadline.clone(),
        lifecycle,
    });

    let unread = RequestBody::wrap(&mut request);

    // The end of this block drops the request and its body, however the handler ended, which
    // gives back what was left unread. A panic is caught around the whole block, from a poll or
    // from dropping what the handler held, so that the rest of the body is still read.
    let outcome = AssertUnwindSafe(async {
        let work = next.run(request);
        tokio::pin!(work);

        tokio::select! {
            biased;
            () = permit.cancelled() => Err(unavailable::closed()),
            () = deadline.passed() => Err(timed_out()),
            // Input may wake the request after its deadline but before the
            // timer driver delivers the notification.
            outcome = poll_fn(|cx| {
                if deadline.has_passed() {
                    return Poll::Ready(Err(timed_out()));
                }

                work.as_mut().poll(cx).map(Ok)
            }) => outcome,
        }
    })
    .catch_unwind()
    .await
    .unwrap_or_else(|payload| Err(panic::internal(payload)));

    // The outcome is settled, so neither the timeout nor the shutdown deadline replaces it
    // here. They end only the reading of the body, after what has already arrived.
    let Some(unread) = unread else {
        return (outcome, false);
    };

    let stop = async {
        tokio::select! {
            () = permit.cancelled() => {},
            () = deadline.passed() => {},
        }
    };

    let reusable = unread.discard(stop).await;

    (outcome, !reusable)
}
