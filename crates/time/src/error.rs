use std::{error::Error, fmt};

/// An error returned when a time calculation exceeds the range of a clock.
///
/// No method of [`Clock`](crate::Clock) returns this error. Code that calculates its own deadline
/// can return it when `clock.now().checked_add(delay)` yields `None`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimeOverflow;

impl fmt::Display for TimeOverflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("time exceeds the range of the clock")
    }
}

impl Error for TimeOverflow {}
