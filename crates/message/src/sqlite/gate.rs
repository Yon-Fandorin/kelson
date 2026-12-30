//! The writer and the waiting caller compete to take a queued request.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use tokio::time;

use super::error::unavailable;
use crate::{Error, Kind, journal::Call};

pub struct Gate {
    taken: AtomicBool,
    until: Instant,
    pub call: Option<Call>,
}

impl Gate {
    pub fn new(until: time::Instant, call: Option<Call>) -> Arc<Self> {
        Arc::new(Self {
            taken: AtomicBool::new(false),
            until: Instant::now() + until.saturating_duration_since(time::Instant::now()),
            call,
        })
    }

    pub fn rejection(&self) -> Option<Error> {
        if self.taken.load(Ordering::Relaxed) {
            return Some(Error::from_kind(Kind::Cancelled));
        }

        if let Some(error) = self.call.as_ref().and_then(Call::rejection) {
            return Some(error);
        }

        (Instant::now() >= self.until).then(timed_out)
    }

    pub fn take(&self) -> bool {
        !self.taken.swap(true, Ordering::Relaxed)
    }
}

pub fn timed_out() -> Error {
    unavailable("timed out waiting for the journal writer")
}
