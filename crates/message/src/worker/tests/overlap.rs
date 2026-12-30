use std::{
    sync::{Arc, atomic::Ordering},
    time::UNIX_EPOCH,
};

use futures_util::poll;
use tokio::{sync::Notify, time};
use tokio_util::sync::CancellationToken;

use super::fixture::{Hold, app, enqueue, serial};
use crate::{
    CancelDecision, Cx, DeliveryPolicy, Handler, Result, Status,
    dispatch::{Dispatch, Routes},
    store::{ReadyAt, Store},
    tests::{APP, Build, Ignore, SECOND, Time, delayed::Delayed},
    worker::{Settings, drive_with},
};

#[tokio::test(start_paused = true)]
async fn a_stalled_claim_cannot_hide_new_memory_work_or_end_drain() -> Result<()> {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    other.claim.block();
    let worker = serial(&app);

    let mut drain = Box::pin(drive_with(&worker, Some(&other), None));
    assert!(poll!(&mut drain).is_pending());

    let id = enqueue(&app, &app.memory, 1)[0];
    time::timeout(SECOND / 2, async {
        tokio::select! {
            result = &mut drain => panic!("drain exited early: {result:?}"),
            () = app.memory.changed().notified() => {}
        }
    })
    .await
    .unwrap();

    assert_eq!(app.memory.status(id), Some(Status::Succeeded));

    other.claim.resume.notify_one();
    assert_eq!(time::timeout(SECOND, drain).await.unwrap()?.len(), 1);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_stalled_finish_does_not_hold_the_last_handler_slot() -> Result<()> {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    other.finish.block();
    enqueue(&app, &other.inner, 1);
    let worker = serial(&app);

    let mut drain = Box::pin(drive_with(&worker, Some(&other), None));
    time::timeout(SECOND / 2, async {
        tokio::select! {
            result = &mut drain => panic!("drain exited early: {result:?}"),
            () = async {
                other.finish.entered.notified().await;
                let id = enqueue(&app, &app.memory, 1)[0];
                app.memory.changed().notified().await;
                assert_eq!(app.memory.status(id), Some(Status::Succeeded));
            } => {}
        }
    })
    .await
    .unwrap();

    other.finish.resume.notify_one();
    assert_eq!(time::timeout(SECOND, drain).await.unwrap()?.len(), 2);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn cancellation_cannot_overtake_registration_of_a_claimed_command() -> Result<()> {
    let app = app(Hold(Arc::default()), DeliveryPolicy::default());
    let other = Delayed::new(&app);
    other.claim.block();
    let id = enqueue(&app, &other.inner, 1)[0];
    let worker = serial(&app);

    let mut drain = Box::pin(drive_with(&worker, Some(&other), None));
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(other.inner.status(id), Some(Status::Running));

    let mut cancel = Box::pin(app.driver.journal.cancel(
        id,
        time::Instant::now(),
        other.cancel(id),
    ));
    assert!(poll!(&mut cancel).is_pending());

    other.claim.resume.notify_one();
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(
        time::timeout(SECOND, cancel).await.unwrap()?,
        Some(CancelDecision::Requested)
    );
    assert_eq!(
        time::timeout(SECOND, drain).await.unwrap()?[0].status,
        Status::Cancelled
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn abandoning_an_unreceived_reply_returns_its_lease() -> Result<()> {
    let app = app(Ignore, DeliveryPolicy::default());
    let other = Delayed::new(&app);
    other.claim.block();
    let id = enqueue(&app, &other.inner, 1)[0];
    let worker = serial(&app);

    let mut drain = Box::pin(drive_with(&worker, Some(&other), None));
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(other.inner.status(id), Some(Status::Running));

    drop(drain);
    assert_eq!(other.inner.status(id), Some(Status::Pending));

    let done = time::timeout(SECOND, drive_with(&worker, Some(&other), None))
        .await
        .unwrap()?;

    assert_eq!(done[0].meta.attempt, 1);

    Ok(())
}

struct Resume {
    wake: Arc<Notify>,
    resumed: Arc<Notify>,
}

impl Handler<Build> for Resume {
    async fn handle(&self, _: &mut Cx, msg: Build) -> Result<()> {
        if msg.id == 0 {
            self.wake.notified().await;
            self.resumed.notify_one();
        }

        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn another_handler_can_unblock_the_writer() -> Result<()> {
    let wake = Arc::new(Notify::new());
    let resumed = Arc::new(Notify::new());
    let app = app(
        Resume {
            wake: wake.clone(),
            resumed: resumed.clone(),
        },
        DeliveryPolicy::default().attempt_timeout(Some(SECOND)),
    );
    let other = Delayed::new(&app);
    other.finish.block();
    enqueue(&app, &other.inner, 2);
    let worker = Settings::new(app);

    let (done, ()) = time::timeout(SECOND * 5, async {
        tokio::join!(drive_with(&worker, Some(&other), None), async {
            other.finish.entered.notified().await;
            wake.notify_one();
            resumed.notified().await;
            time::advance(2 * SECOND).await;
            other.finish.resume.notify_one();
        })
    })
    .await
    .unwrap();

    assert!(done?.iter().all(|d| d.status == Status::Succeeded));

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn later_completions_free_slots_while_the_first_write_waits() -> Result<()> {
    let wake = Arc::new(Notify::new());
    let app = app(
        Resume {
            wake: wake.clone(),
            resumed: Arc::default(),
        },
        DeliveryPolicy::default(),
    );
    let other = Delayed::new(&app);
    other.finish.block();
    enqueue(&app, &other.inner, 2);
    let worker = Settings {
        limit: 2,
        ..Settings::new(app.clone())
    };

    let (done, ()) = time::timeout(SECOND / 2, async {
        tokio::join!(drive_with(&worker, Some(&other), None), async {
            other.finish.entered.notified().await;
            let ids = enqueue(&app, &app.memory, 2);
            wake.notify_one();
            while app.memory.status(ids[1]) != Some(Status::Succeeded) {
                app.memory.changed().notified().await;
            }

            assert_eq!(other.finish.calls.load(Ordering::Relaxed), 1);
            wake.notify_one();
            other.finish.resume.notify_one();
        })
    })
    .await
    .unwrap();

    assert_eq!(done?.len(), 4);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn drain_checks_both_stores_again_after_the_last_handler() -> Result<()> {
    let mut routes = Routes::default();
    let wake = Arc::new(Notify::new());
    routes.register::<Build>(
        APP,
        Resume {
            wake: wake.clone(),
            resumed: Arc::default(),
        },
        DeliveryPolicy::default(),
    )?;
    let clock = Arc::new(Time::default());
    let app = Dispatch::new("test", clock.clone(), routes);
    let other = Delayed::new(&app);
    let mut job = app.encode(Build { id: 1 }, None, Default::default())?;
    job.visible_at = Some(ReadyAt {
        wall: UNIX_EPOCH + SECOND,
        monotonic: None,
    });
    other.inner.enqueue(vec![job])?;
    let worker = serial(&app);
    other.claim.block();

    let mut drain = Box::pin(drive_with(&worker, Some(&other), None));
    assert!(poll!(&mut drain).is_pending());
    enqueue(&app, &app.memory, 1);
    assert!(poll!(&mut drain).is_pending());
    other.claim.resume.notify_one();
    assert!(poll!(&mut drain).is_pending());

    clock.advance(SECOND);
    wake.notify_one();

    assert_eq!(time::timeout(SECOND / 2, drain).await.unwrap()?.len(), 2);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_delayed_claim_does_not_prevent_expiry_at_capacity() -> Result<()> {
    let mut routes = Routes::default();
    let wake = Arc::new(Notify::new());
    routes.register::<Build>(APP, Hold(wake), DeliveryPolicy::default())?;
    let clock = Arc::new(Time::default());
    let app = Dispatch::new("test", clock.clone(), routes);
    let other = Delayed::new(&app);
    other.claim.block();
    enqueue(&app, &other.inner, 1);
    let worker = serial(&app);
    let stop = CancellationToken::new();

    let mut run = Box::pin(drive_with(&worker, Some(&other), Some(&stop)));
    assert!(poll!(&mut run).is_pending());

    enqueue(&app, &app.memory, 1);
    assert!(poll!(&mut run).is_pending());
    other.claim.resume.notify_one();
    assert!(poll!(&mut run).is_pending());

    let mut job = app.encode(Build { id: 2 }, None, Default::default())?;
    job.expires_at = Some(UNIX_EPOCH + SECOND);
    let id = other.inner.enqueue(vec![job])?[0].id;
    assert!(poll!(&mut run).is_pending());

    clock.advance(SECOND);
    time::advance(SECOND).await;
    assert!(poll!(&mut run).is_pending());

    assert_eq!(other.inner.status(id), Some(Status::Expired));

    Ok(())
}
