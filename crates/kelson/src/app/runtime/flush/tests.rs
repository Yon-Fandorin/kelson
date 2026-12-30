use kelson_lifecycle::{Clock, SystemClock};

use super::*;
use crate::{RunError, shutdown::Control};

#[tokio::test(start_paused = true)]
async fn stderr_thread_startup_does_not_consume_paused_app_time() {
    use std::sync::mpsc;

    use tokio::time;

    let mut control = Control::new();
    control.total = Some(Duration::from_nanos(1));
    control.handle.request_shutdown();
    let mut budget = Budget::new(&control, Ok(()));
    let (started, timeout) = mpsc::channel();
    let (release, hold) = mpsc::channel::<()>();
    let wait = flush_stderr(&mut budget, move |limit| {
        started.send(limit).unwrap();

        hold.recv().is_ok()
    });

    tokio::join!(
        biased;
        wait,
        async {
            // Keep Tokio from advancing until the flush thread starts waiting.
            let limit = timeout.recv().expect("stderr flush was skipped");
            assert!(!limit.is_zero());
            assert_eq!(control.handle.requested_at(), Some(SystemClock.now()));
            time::advance(Duration::from_millis(1)).await;
        }
    );
    release.send(()).unwrap();
    assert!(matches!(
        budget.take_result(),
        Err(RunError::ShutdownDeadline)
    ));
}
