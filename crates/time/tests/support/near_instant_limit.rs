use std::time::{Duration, Instant};

pub fn near_instant_limit(mut instant: Instant) -> Instant {
    let mut step = Duration::MAX;
    while !step.is_zero() {
        if let Some(next) = instant.checked_add(step) {
            instant = next;
        }

        step /= 2;
    }

    instant
}
