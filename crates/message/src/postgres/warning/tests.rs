use std::time::Duration;

use tokio::time::{self, Instant};

use super::warning_due;

#[tokio::test(start_paused = true)]
async fn repeated_warnings_are_limited_to_one_per_minute() {
    let mut next = Instant::now();
    for (seconds, expected) in [(0, true), (59, false), (1, true)] {
        time::advance(Duration::from_secs(seconds)).await;
        assert_eq!(warning_due(&mut next), expected);
    }
}
