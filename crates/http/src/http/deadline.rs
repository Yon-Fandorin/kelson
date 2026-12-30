//! Tracks a request's deadline as it changes after admission.

use std::{
    future,
    time::{Duration, Instant},
};

use kelson_error::{Error, Kind, builtin};
use kelson_lifecycle::{Clock, SystemClock};
use tokio::sync::watch;

// Deadline of one request. The request carries a copy in its extensions, through which
// `RequestTimeout` moves the deadline that the service waits for.
#[derive(Clone, Debug)]
pub struct Deadline {
    start: Instant,

    // `None` is a deadline too far ahead to represent.
    end: watch::Sender<Option<Instant>>,
}

impl Deadline {
    pub fn new(timeout: Duration) -> Self {
        let start = SystemClock.now();

        Self {
            start,
            end: watch::Sender::new(start.checked_add(timeout)),
        }
    }

    // Moves the deadline to `timeout` after the start of the request.
    pub fn set_timeout(&self, timeout: Duration) {
        self.end.send_replace(self.start.checked_add(timeout));
    }

    pub fn remaining(&self) -> Option<Duration> {
        self.end
            .borrow()
            .map(|end| end.saturating_duration_since(SystemClock.now()))
    }

    pub fn has_passed(&self) -> bool {
        self.remaining() == Some(Duration::ZERO)
    }

    // Waits until the deadline passes, wherever it moves in the meantime.
    pub async fn passed(&self) {
        let mut changes = self.end.subscribe();

        loop {
            let end = *changes.borrow_and_update();
            let wait = async {
                match end {
                    Some(end) => SystemClock.sleep_until(end).await,
                    None => future::pending().await,
                }
            };

            // Changes are checked first, so that a later deadline set just before the earlier
            // one passed is seen. `self` holds a sender, so the channel stays open.
            tokio::select! {
                biased;
                _ = changes.changed() => {},
                () = wait => return,
            }
        }
    }
}

pub fn timed_out() -> Error {
    Error::new(Kind::DeadlineExceeded, builtin::TIMEOUT)
}
