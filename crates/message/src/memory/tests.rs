use std::{sync::Arc, time::UNIX_EPOCH};

use tokio::time;

use super::*;
use crate::{
    CancelDecision, Clock, DeliveryPolicy, Message, MessageKind, Result, Status,
    dispatch::{Dispatch, Routes},
    store::{self, Claim, Commit, Entry, Finish, Outcome, ReadyAt, Slots, Store},
    tests::{APP, Build, Ignore, SECOND, Time},
};

fn app() -> (Arc<Dispatch>, Arc<Time>) {
    let clock = Arc::new(Time::default());
    let mut routes = Routes::default();
    routes
        .register::<Build>(APP, Ignore, DeliveryPolicy::default())
        .unwrap();

    (Dispatch::new("test", clock.clone(), routes), clock)
}

fn jobs(app: &Dispatch, keys: &[u32]) -> Vec<Entry> {
    keys.iter()
        .map(|&id| app.encode(Build { id }, None, Default::default()).unwrap())
        .collect()
}

fn slots() -> Vec<Slots> {
    vec![Slots {
        route: 0,
        kind: Build::KIND,
        group: APP.into(),
        topic: Build::TOPIC,
        version: 1,
        available: 10,
    }]
}

async fn take(memory: &Memory) -> Claim {
    let mut jobs = memory.claim(slots(), usize::MAX).await.unwrap().claimed;
    assert_eq!(jobs.len(), 1);

    jobs.pop().unwrap()
}

#[tokio::test(start_paused = true)]
async fn store_contract() -> Result<()> {
    let clock = Arc::new(Time::default());
    let store = Memory::new(clock.clone(), store::tests::registrations());

    store::tests::check(&store, |delay| clock.advance(delay)).await
}

#[tokio::test(start_paused = true)]
async fn either_clock_can_make_a_job_ready() -> Result<()> {
    let (app, clock) = app();
    let memory = &app.memory;
    let mut messages = jobs(&app, &[1, 2]);
    messages[0].visible_at = Some(ReadyAt {
        wall: UNIX_EPOCH + SECOND * 3,
        monotonic: Some(clock.now() + SECOND),
    });
    messages[1].visible_at = Some(ReadyAt {
        wall: UNIX_EPOCH + SECOND,
        monotonic: Some(clock.now() + SECOND * 3),
    });
    let ids = memory.enqueue(messages)?;

    let next = memory.next_ready(slots()).await?.unwrap();
    assert_eq!(next.wall, UNIX_EPOCH + SECOND);
    assert_eq!(next.monotonic, Some(clock.now() + SECOND));
    assert!(memory.claim(slots(), usize::MAX).await?.claimed.is_empty());

    time::advance(SECOND).await;
    assert_eq!(take(memory).await.message.meta.id, ids[0].id);

    clock.advance(SECOND);
    assert_eq!(take(memory).await.message.meta.id, ids[1].id);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn expiry_reaches_waiters_without_slots_and_drops_late_outputs() -> Result<()> {
    let (app, clock) = app();
    let memory = &app.memory;
    let mut messages = jobs(&app, &[1, 1, 1]);
    for job in &mut messages[..2] {
        job.expires_at = Some(UNIX_EPOCH + SECOND);
    }

    let ids = memory.enqueue(messages)?;
    let first = take(memory).await;

    assert_eq!(
        memory.next_ready(vec![]).await?.unwrap().wall,
        UNIX_EPOCH + SECOND
    );

    clock.advance(SECOND);
    let mut no_room = slots();
    no_room[0].available = 0;
    let batch = memory.claim(no_room, usize::MAX).await?;

    assert_eq!(batch.expired.len(), 1);
    assert_eq!(batch.expired[0].meta.id, ids[1].id);

    let outcome = Outcome::Succeeded(jobs(&app, &[2]));
    let commits = memory
        .finish(vec![Finish {
            lease: first.lease,
            block_key: false,
            outcome,
        }])
        .await?;

    assert!(
        matches!(&commits[..], [Commit::Stored { status: Status::Expired, outputs, .. }] if outputs.is_empty())
    );
    assert_eq!(take(memory).await.message.meta.id, ids[2].id);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn cancellation_keeps_the_key_until_release() -> Result<()> {
    let (app, _) = app();
    let memory = &app.memory;
    let ids = memory.enqueue(jobs(&app, &[1, 1, 1]))?;
    let first = take(memory).await;

    assert_eq!(
        memory.cancel(ids[0].id).await?,
        Some(CancelDecision::Requested)
    );
    assert_eq!(
        memory.cancel(ids[0].id).await?,
        Some(CancelDecision::AlreadyRequested)
    );
    assert!(memory.claim(slots(), usize::MAX).await?.claimed.is_empty());
    assert_eq!(
        memory.cancel(ids[1].id).await?,
        Some(CancelDecision::Cancelled)
    );

    memory.release(first.lease);
    assert_eq!(memory.status(ids[0].id), Some(Status::Cancelled));
    assert_eq!(take(memory).await.message.meta.id, ids[2].id);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn only_finished_commands_count_toward_the_history_limit() -> Result<()> {
    let (app, _) = app();
    let memory = &app.memory;
    let ids = memory.enqueue(jobs(&app, &vec![1; 10_002]))?;

    for job in &ids[1..] {
        assert_eq!(
            memory.cancel(job.id).await?,
            Some(CancelDecision::Cancelled)
        );
    }

    assert_eq!(memory.status(ids[0].id), Some(Status::Pending));
    assert_eq!(memory.status(ids[1].id), None);
    assert_eq!(memory.status(ids[2].id), Some(Status::Cancelled));

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_due_job_competes_with_new_work_for_the_last_slot() -> Result<()> {
    let (app, clock) = app();
    let mut messages = jobs(&app, &[1, 2]);
    messages[0].visible_at = Some(ReadyAt {
        wall: UNIX_EPOCH + SECOND,
        monotonic: None,
    });
    let ids = app.memory.enqueue(messages)?;

    clock.advance(SECOND);
    let mut one = slots();
    one[0].available = 1;

    assert_eq!(
        app.memory.claim(one, usize::MAX).await?.claimed[0]
            .message
            .meta
            .id,
        ids[0].id
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn running_cancel_ignores_wall_time_and_discards_late_success_and_outputs() -> Result<()> {
    let (app, clock) = app();
    let mut input = jobs(&app, &[1]);
    input[0].expires_at = Some(UNIX_EPOCH + SECOND);
    let id = app.memory.enqueue(input)?[0].id;
    let claim = take(&app.memory).await;

    clock.advance(SECOND);
    assert_eq!(
        app.memory.cancel(id).await?,
        Some(CancelDecision::Requested)
    );

    clock.reset();
    let commits = app
        .memory
        .finish(vec![Finish {
            lease: claim.lease,
            block_key: false,
            outcome: Outcome::Succeeded(jobs(&app, &[2])),
        }])
        .await?;

    assert!(
        matches!(&commits[..], [Commit::Stored { status: Status::Cancelled, outputs, .. }] if outputs.is_empty())
    );
    assert!(
        app.memory
            .claim(slots(), usize::MAX)
            .await?
            .claimed
            .is_empty()
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn events_without_subscribers_do_not_set_the_append_clock() -> Result<()> {
    let (app, clock) = app();
    clock.advance(10 * SECOND);
    let mut event = jobs(&app, &[1]);
    event[0].target = None;
    event[0].kind = MessageKind::Event;
    app.memory.enqueue(event)?;

    clock.reset();
    let mut input = jobs(&app, &[1, 1]);
    input[0].visible_at = Some(ReadyAt {
        wall: UNIX_EPOCH + 5 * SECOND,
        monotonic: None,
    });
    let ids = app.memory.enqueue(input)?;

    assert_eq!(take(&app.memory).await.message.meta.id, ids[1].id);

    Ok(())
}
