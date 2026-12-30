//! Checks shutdown during a claim and while a handler is running.

use std::sync::{Arc, atomic::Ordering};

use futures_util::poll;
use tokio::{sync::Notify, task, time};
use tokio_util::sync::CancellationToken;

use super::fixture::{Hold, app, enqueue, serial};
use crate::{
    DeliveryPolicy, Result, Status,
    tests::{Ignore, SECOND, delayed::Delayed},
    worker::{drive, drive_with},
};

#[tokio::test(start_paused = true)]
async fn closing_during_claim_releases_the_batch_without_claiming_again() -> Result<()> {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    other.claim.block();
    let id = enqueue(&app, &other.inner, 1)[0];
    let worker = serial(&app);
    let stop = CancellationToken::new();

    let mut run = Box::pin(drive_with(&worker, Some(&other), Some(&stop)));
    assert!(poll!(&mut run).is_pending());

    stop.cancel();
    other.flush.block();
    other.claim.resume.notify_one();
    assert!(poll!(&mut run).is_pending());
    assert_eq!(other.inner.status(id), Some(Status::Pending));

    other.flush.resume.notify_one();
    time::timeout(SECOND, run).await.unwrap()?;

    assert_eq!(other.claim.calls.load(Ordering::Relaxed), 1);
    assert_eq!(other.inner.status(id), Some(Status::Pending));

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn shutdown_waits_for_running_work_and_stops_admission() -> Result<()> {
    let gate = Arc::new(Notify::new());
    let app = app(Hold(gate.clone()), DeliveryPolicy::default());
    let jobs = enqueue(&app, &app.memory, 2);
    let worker = serial(&app);
    let stop = CancellationToken::new();

    let mut run = Box::pin(drive(&worker, Some(&stop)));
    assert!(poll!(&mut run).is_pending());
    task::yield_now().await;

    stop.cancel();
    assert!(poll!(&mut run).is_pending());
    gate.notify_one();
    time::timeout(SECOND, run).await.unwrap()?;

    assert_eq!(app.memory.status(jobs[0]), Some(Status::Succeeded));
    assert_eq!(app.memory.status(jobs[1]), Some(Status::Pending));

    Ok(())
}
