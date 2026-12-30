//! Calculates the delay before the next delivery attempt.

use std::{
    hash::{BuildHasher, RandomState},
    time::Duration,
};

use crate::{DeliveryPolicy, Retry};

pub fn delay(policy: DeliveryPolicy, attempt: u32, retry: Retry) -> Option<Duration> {
    if retry == Retry::Never || attempt > policy.max_retries {
        return None;
    }

    let mut cap = policy.backoff;
    for _ in 1..attempt {
        if cap == policy.max_delay {
            break;
        }

        cap = cap.saturating_mul(2).min(policy.max_delay);
    }

    // Keep the first delay exact and sample the upper half of later intervals.
    let floor = policy.backoff.max(cap - cap / 2);
    if floor == cap {
        return Some(cap);
    }

    let sample = u128::from(RandomState::new().hash_one(attempt));
    let extra = (sample * ((cap - floor).as_nanos() + 1)) >> u64::BITS;

    Some(floor + Duration::from_nanos(extra as u64))
}

#[cfg(test)]
mod tests;
