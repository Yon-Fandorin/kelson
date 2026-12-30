use kelson_lifecycle::{DrainOutcome, Shutdown};

use super::*;

#[tokio::test]
async fn opening_admission_counts_the_service_in_the_drain() {
    let control = Control::new();
    let mut lifecycle = Lifecycle::new();
    let permit = control.open(&mut lifecycle);
    let shutdown = Shutdown::new(Duration::ZERO, Duration::ZERO);
    let outcome = lifecycle.shutdown(&SystemClock, shutdown).await.unwrap();

    assert!(matches!(outcome, DrainOutcome::TimedOut { in_flight: 1 }));
    drop(permit);
}
