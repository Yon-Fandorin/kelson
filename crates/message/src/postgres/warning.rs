//! Limits repeated warnings during journal writes and commit confirmation to one per minute.

use std::time::Duration;

use tokio::time::Instant;

const WARNING_INTERVAL: Duration = Duration::from_secs(60);

pub fn warning_due(next: &mut Instant) -> bool {
    let due = Instant::now() >= *next;
    if due {
        *next = Instant::now() + WARNING_INTERVAL;
    }

    due
}

#[cfg(test)]
mod tests;
