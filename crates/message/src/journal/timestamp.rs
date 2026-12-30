//! Converts journal timestamps to and from nanoseconds since the Unix epoch.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Error, Kind, Result};

// Integer nanoseconds preserve the order of sub-millisecond schedules.
pub fn timestamp(at: SystemTime) -> Result<i64> {
    at.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|age| age.as_nanos().try_into().ok())
        .ok_or_else(|| Error::from_kind(Kind::InvalidArgument).context("invalid journal timestamp"))
}

pub fn time(ns: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(ns as u64)
}

pub fn after(now: i64, delay: Duration) -> i64 {
    now.saturating_add(i64::try_from(delay.as_nanos()).unwrap_or(i64::MAX))
}
