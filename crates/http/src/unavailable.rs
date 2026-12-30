//! Errors for requests refused at admission or cancelled during shutdown.

use std::time::Duration;

use kelson_error::{Error, Kind, builtin};
use kelson_lifecycle::Phase;

const RETRY_AFTER: Duration = Duration::from_secs(1);

pub fn refused(phase: Phase) -> Error {
    match phase {
        Phase::Draining | Phase::Stopped => closed(),
        // Startup may have finished between the refusal and the phase check.
        _ => Error::from_kind(Kind::Unavailable).with_retry_after(RETRY_AFTER),
    }
}

pub fn closed() -> Error {
    Error::new(Kind::Unavailable, builtin::DRAINING).with_retry_after(RETRY_AFTER)
}
