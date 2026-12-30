use std::time::{Duration, Instant};

use kelson_time::{Clock, TimeOverflow};

use crate::isolated::Isolated;

pub async fn wait_for_budget(
    clock: &(impl Clock + ?Sized),
    start: Instant,
    duration: Duration,
) -> Result<(), TimeOverflow> {
    if duration.is_zero() {
        return Ok(());
    }

    let deadline = start.checked_add(duration).ok_or(TimeOverflow)?;

    // The clock is application code, so its sleep's destructor must not
    // replace the shutdown result.
    Isolated::new(clock.sleep_until(deadline)).await;

    Ok(())
}
