//! Checks when idle journal polling sleeps and what wakes it.

use std::sync::atomic::Ordering;

use futures_util::poll;
use tokio::time;
use tokio_util::sync::CancellationToken;

use super::fixture::{app, enqueue, serial};
use crate::{
    DeliveryPolicy, Result, Status,
    store::Store,
    tests::{Ignore, SECOND, delayed::Delayed},
    worker::{Settings, drive_with},
};

#[tokio::test(start_paused = true)]
async fn an_idle_journal_sleeps_through_memory_completions() -> Result<()> {
    for limit in [1, usize::MAX] {
        let app = app(Ignore, DeliveryPolicy::default());
        let other = Delayed::new(&app);
        enqueue(&app, &app.memory, 100);
        let worker = Settings {
            limit,
            ..Settings::new(app)
        };

        let done = time::timeout(SECOND, drive_with(&worker, Some(&other), None))
            .await
            .unwrap()?;

        assert_eq!(done.len(), 100);
        let calls = other.claim.calls.load(Ordering::Relaxed);
        assert!(calls <= 2, "{calls} claims with limit {limit:?}");
    }

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn journal_submission_wakes_its_own_waiter_before_the_poll_interval() {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    let worker = serial(&app);
    let stop = CancellationToken::new();

    let mut run = Box::pin(drive_with(&worker, Some(&other), Some(&stop)));
    assert!(poll!(&mut run).is_pending());
    assert_eq!(other.claim.calls.load(Ordering::Relaxed), 1);

    let id = enqueue(&app, &other.inner, 1)[0];
    time::timeout(SECOND / 2, async {
        tokio::select! {
            result = &mut run => panic!("worker exited early: {result:?}"),
            () = other.inner.changed().notified() => {}
        }
    })
    .await
    .unwrap();

    assert_eq!(other.inner.status(id), Some(Status::Succeeded));
}
