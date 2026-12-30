//! Checks how the scheduler shares handler slots across stores and routes.

use std::{
    sync::{Arc, atomic::Ordering},
    time::UNIX_EPOCH,
};

use futures_util::poll;
use tokio::{sync::Notify, task, time};
use tokio_util::sync::CancellationToken;

use super::fixture::{Hold, app, enqueue, serial};
use crate::{
    DeliveryPolicy, Queue, Result, Status,
    dispatch::{Dispatch, Routes},
    tests::{Build, Ignore, Ready, SECOND, Time, delayed::Delayed},
    worker::{Settings, drive_with},
};

#[tokio::test(start_paused = true)]
async fn one_slot_rotates_between_backlogged_stores() -> Result<()> {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    enqueue(&app, &app.memory, 8);
    enqueue(&app, &other.inner, 8);
    let worker = serial(&app);

    let done = time::timeout(SECOND, drive_with(&worker, Some(&other), None))
        .await
        .unwrap()?;

    assert_eq!(done.len(), 16);
    for pair in done.as_chunks::<2>().0 {
        assert_eq!(
            (pair[0].queue, pair[1].queue),
            (Queue::Memory, Queue::Journal)
        );
    }

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn new_memory_work_cannot_take_the_journals_turn_on_release() -> Result<()> {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    enqueue(&app, &app.memory, 1);
    enqueue(&app, &other.inner, 1);
    let worker = serial(&app);

    let mut drain = Box::pin(drive_with(&worker, Some(&other), None));
    assert!(poll!(&mut drain).is_pending());
    let next = app.encode(Build { id: 2 }, None, Default::default())?;
    app.memory.enqueue(vec![next])?;
    task::yield_now().await;

    let done = time::timeout(SECOND, drain).await??;
    assert_eq!(done[1].queue, Queue::Journal);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn both_stores_waking_together_preserves_the_other_stores_turn() {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    let first = enqueue(&app, &app.memory, 1)[0];
    let worker = serial(&app);
    let stop = CancellationToken::new();

    let mut run = Box::pin(drive_with(&worker, Some(&other), Some(&stop)));
    assert!(poll!(&mut run).is_pending());
    task::yield_now().await;
    assert!(poll!(&mut run).is_pending());

    assert_eq!(app.memory.status(first), Some(Status::Succeeded));

    let local = enqueue(&app, &app.memory, 1)[0];
    let remote = enqueue(&app, &other.inner, 1)[0];

    assert!(poll!(&mut run).is_pending());
    assert_eq!(other.inner.status(remote), Some(Status::Running));
    assert_eq!(app.memory.status(local), Some(Status::Pending));
}

#[tokio::test(start_paused = true)]
async fn zero_slots_still_report_expiry() -> Result<()> {
    let wake = Arc::new(Notify::new());
    let app = app(Hold(wake.clone()), DeliveryPolicy::default());
    let other = Delayed::new(&app);
    enqueue(&app, &app.memory, 1);
    let worker = serial(&app);

    let mut drain = Box::pin(drive_with(&worker, Some(&other), None));
    assert!(poll!(&mut drain).is_pending());

    let mut expired = app.encode(Build { id: 2 }, None, Default::default())?;
    expired.expires_at = Some(UNIX_EPOCH);
    let expired = other.inner.enqueue(vec![expired])?[0].id;
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(other.inner.status(expired), Some(Status::Expired));

    wake.notify_one();
    let done = time::timeout(SECOND, drain).await.unwrap()?;

    assert!(
        done.iter()
            .any(|d| d.status == Status::Expired && d.meta.id == expired)
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn both_stores_share_ten_slots_and_return_unused_reservations() {
    let app = app(Hold(Arc::default()), DeliveryPolicy::default());
    let other = Delayed::new(&app);
    let a = enqueue(&app, &app.memory, 6);
    let b = enqueue(&app, &other.inner, 5);
    let worker = Settings::new(app.clone());

    let mut run = Box::pin(drive_with(&worker, Some(&other), None));
    assert!(poll!(&mut run).is_pending());

    assert_eq!(app.memory.status(a[5]), Some(Status::Running));
    assert_eq!(other.inner.status(b[3]), Some(Status::Running));
    assert_eq!(other.inner.status(b[4]), Some(Status::Pending));

    drop(run);
    task::yield_now().await;

    assert_eq!(app.memory.status(a[0]), Some(Status::Pending));
    assert_eq!(other.inner.status(b[3]), Some(Status::Pending));
}

#[tokio::test(start_paused = true)]
async fn one_slot_checks_every_route_in_one_request_and_rotates() -> Result<()> {
    let mut routes = Routes::default();
    routes.register::<Ready>("one", Ignore, DeliveryPolicy::default())?;
    routes.register::<Ready>("two", Ignore, DeliveryPolicy::default())?;
    let app = Dispatch::new("test", Arc::new(Time::default()), routes);
    let store = Delayed::new(&app);
    let worker = serial(&app);

    let done = time::timeout(SECOND, drive_with(&worker, Some(&store), None))
        .await
        .unwrap()?;

    assert!(done.is_empty());
    assert_eq!(store.claim.calls.load(Ordering::Relaxed), 1);

    for _ in 0..3 {
        store
            .inner
            .enqueue(vec![app.encode(Ready, None, Default::default())?])?;
    }

    let done = time::timeout(SECOND, drive_with(&worker, Some(&store), None))
        .await
        .unwrap()?;
    let groups: Vec<_> = done.iter().map(|d| d.group.as_str()).collect();

    assert_eq!(groups, ["one", "two", "one", "two", "one", "two"]);

    Ok(())
}
