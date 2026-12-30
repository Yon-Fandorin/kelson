//! Tests advance the wall clock and Tokio's paused monotonic clock independently.

use std::{
    pin::Pin,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use kelson_time::{Clock, SystemClock};

pub struct Time(Mutex<SystemTime>);

impl Default for Time {
    fn default() -> Self {
        Self(Mutex::new(UNIX_EPOCH))
    }
}

impl Time {
    pub fn reset(&self) {
        *self.0.lock().unwrap() = UNIX_EPOCH;
    }

    pub fn advance(&self, delay: Duration) {
        *self.0.lock().unwrap() += delay;
    }
}

impl Clock for Time {
    fn now(&self) -> Instant {
        SystemClock.now()
    }

    fn wall_time(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }

    fn sleep_until(&self, at: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        SystemClock.sleep_until(at)
    }
}
