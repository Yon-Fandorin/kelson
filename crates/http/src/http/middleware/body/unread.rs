use std::time::Duration;

use axum::body::{Body, HttpBody};
use http_body_util::{BodyExt, Limited};
use tokio::{sync::oneshot, task, time};

// Most bytes that `Unread::discard` reads.
const DISCARD_BYTES: usize = 2 * 1024 * 1024;

// Longest time for which `Unread::discard` holds back a response. The request timeout can
// be far longer, and a peer that was refused would keep its connection and its admission
// permit for that long by sending slowly.
const DISCARD_TIME: Duration = Duration::from_secs(5);

// Most frames that `Unread::discard` reads once it has been told to stop, so that a body
// which keeps arriving does not hold the response back.
const ARRIVED_FRAMES: usize = 1024;

// The rest of a `RequestBody` dropped before its end or after a read failure.
pub struct Unread(pub oneshot::Receiver<Option<Body>>);

impl Unread {
    // Reads and drops what the application left of the body, until `stop` completes and for
    // at most `DISCARD_TIME`. What has arrived by then is still read. Returns whether the
    // connection can take another request.
    //
    // Without this, hyper closes the connection without announcing it. A client that is
    // still sending can then fail before it reads the response, and one that keeps the
    // connection fails on its next request.
    pub async fn discard(mut self, stop: impl Future) -> bool {
        // Nothing arrives for a body that was read to its end or that the application holds.
        let Ok(rest) = self.0.try_recv() else {
            return true;
        };

        let Some(rest) = rest.filter(|rest| rest.size_hint().lower() <= DISCARD_BYTES as u64)
        else {
            return false;
        };

        let mut rest = Limited::new(rest, DISCARD_BYTES);
        let stop = time::timeout(DISCARD_TIME, stop);
        tokio::pin!(stop);
        let mut stopped = false;
        let mut arrived = 0;

        loop {
            let frame = tokio::select! {
                biased;
                _ = &mut stop, if !stopped => {
                    stopped = true;
                    continue;
                },
                frame = rest.frame() => frame,
                // Another turn of the connection brought nothing, so nothing more has arrived.
                () = task::yield_now(), if stopped => return false,
            };

            match frame {
                None => return true,
                Some(Err(_)) => return false,
                Some(Ok(_)) if stopped => {
                    arrived += 1;
                    if arrived == ARRIVED_FRAMES {
                        return false;
                    }
                },
                // Even a body that is always ready must give the timer a turn.
                Some(Ok(_)) => task::coop::consume_budget().await,
            }
        }
    }
}
