use std::{sync::Arc, time::UNIX_EPOCH};

use tokio::time;

use super::fixture::{Cache, Stage, routes};
use crate::{
    Clock, Cx, DeliveryPolicy, Handler, Message, OnExhausted, Queue, Result, Retry, Status,
    dispatch::{Dispatch, Route},
    memory::Memory,
    store::ReadyAt,
    tests::{Build, Ready, SECOND, Time, delayed::Delayed},
    worker::{Settings, drive, drive_with},
};

struct Defer;

impl Handler<Build> for Defer {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        cx.send(Cache)?;
        cx.snooze(SECOND)
    }
}

#[tokio::test(start_paused = true)]
async fn snoozing_discards_outputs_and_pins_a_scheduled_head_without_spending_an_attempt()
-> Result<()> {
    let clock = Arc::new(Time::default());
    let app = Dispatch::new(
        "test",
        clock.clone(),
        routes(Defer, DeliveryPolicy::default())?,
    );
    let mut job = app.encode(Build { id: 1 }, None, Default::default())?;
    let id = job.meta.id;
    job.visible_at = Some(ReadyAt {
        wall: UNIX_EPOCH + 10 * SECOND,
        monotonic: Some(clock.now() + SECOND),
    });
    app.memory.enqueue(vec![job])?;
    let worker = Settings::new(app.clone());

    time::advance(SECOND).await;
    let first = time::timeout(3 * SECOND, drive(&worker, None))
        .await
        .unwrap()?;

    assert_eq!(first.len(), 1);
    assert_eq!(first[0].status, Status::Snoozed);

    app.memory.enqueue(vec![app.encode(
        Build { id: 1 },
        None,
        Default::default(),
    )?])?;
    assert!(
        time::timeout(3 * SECOND, drive(&worker, None))
            .await
            .unwrap()?
            .is_empty()
    );

    time::advance(SECOND).await;
    let next = time::timeout(3 * SECOND, drive(&worker, None))
        .await
        .unwrap()?;

    assert_eq!(next[0].meta.id, id);
    assert_eq!(next[0].meta.attempt, 1);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_journal_attempt_commits_events_locally_then_hands_volatile_commands_to_memory()
-> Result<()> {
    let app = Dispatch::new(
        "test",
        Arc::new(Time::default()),
        routes(Stage, DeliveryPolicy::default())?,
    );
    let store = Arc::new(Memory::new(
        app.clock.clone(),
        app.routes.iter().map(Route::registration),
    ));
    store.enqueue(vec![app.encode(
        Build { id: 1 },
        None,
        Default::default(),
    )?])?;
    let worker = Settings::new(app.clone());

    let deliveries = time::timeout(SECOND, drive_with(&worker, Some(&store), None))
        .await
        .unwrap()?;

    assert_eq!(deliveries.len(), 4);
    assert_eq!(
        deliveries
            .iter()
            .filter(|d| d.queue == Queue::Journal && d.meta.topic == Ready::TOPIC)
            .count(),
        2
    );
    assert!(
        deliveries
            .iter()
            .any(|d| d.queue == Queue::Memory && d.meta.topic == Cache::TOPIC)
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn rejected_journal_outputs_end_a_memory_attempt_without_retry() -> Result<()> {
    let routes = routes(Stage, DeliveryPolicy::default())?;
    let app = Dispatch::new("test", Arc::new(Time::default()), routes);
    let mut store = Delayed::new(&app);
    Arc::get_mut(&mut store).unwrap().reject_outputs = true;
    app.memory.enqueue(vec![app.encode(
        Build { id: 1 },
        None,
        Default::default(),
    )?])?;

    let done = drive_with(&Settings::new(app), Some(&store), None).await?;
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].status, Status::Dead);
    assert_eq!(done[0].retry, Some(Retry::Never));

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn store_rejection_suppresses_volatile_commands_and_blocks_the_key() -> Result<()> {
    let policy = DeliveryPolicy::default().on_exhausted(OnExhausted::Block);
    let routes = routes(Stage, policy)?;
    let app = Dispatch::new("test", Arc::new(Time::default()), routes);
    let mut store = Delayed::new(&app);
    Arc::get_mut(&mut store).unwrap().reject_outputs = true;
    store.inner.enqueue(vec![
        app.encode(Build { id: 1 }, None, Default::default())?,
        app.encode(Build { id: 1 }, None, Default::default())?,
    ])?;
    let worker = Settings::new(app.clone());

    let done = time::timeout(SECOND, drive_with(&worker, Some(&store), None))
        .await
        .unwrap()?;

    assert_eq!(done.len(), 1);
    assert_eq!(done[0].status, Status::Dead);
    assert!(
        time::timeout(3 * SECOND, drive(&worker, None))
            .await
            .unwrap()?
            .is_empty()
    );

    Ok(())
}
