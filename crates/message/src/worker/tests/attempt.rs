use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::UNIX_EPOCH,
};

use futures_util::poll;
use tokio::{sync::Notify, task, time};
use tokio_util::sync::CancellationToken;
use tracing::{Event, Level, Subscriber, subscriber};
use tracing_subscriber::{
    Layer,
    layer::{Context, SubscriberExt},
};

use super::fixture::{Hold, app, enqueue};
use crate::{
    CancelDecision, Cx, DeliveryPolicy, Error, Handler, Kind, OnExhausted, Queue, Result, Status,
    dispatch::{Dispatch, Routes},
    store::{Outcome, Store},
    tests::{APP, Build, Ignore, SECOND, Time, delayed::Delayed},
    worker::{Settings, attempt, drive, drive_with},
};

#[tokio::test(start_paused = true)]
async fn three_interruptions_end_the_delivery_without_invoking_the_handler() -> Result<()> {
    let app = app(
        Ignore,
        DeliveryPolicy::default().on_exhausted(OnExhausted::Block),
    );
    enqueue(&app, &app.memory, 2);
    let route = &app.routes[0];
    let batch = app
        .memory
        .claim(vec![route.slots.clone()], usize::MAX)
        .await?;

    for (mut claim, stops) in batch.claimed.into_iter().zip([2, 3]) {
        claim.interruptions = stops;
        let result = attempt::run(
            &app,
            route,
            Queue::Journal,
            true,
            claim,
            CancellationToken::new(),
        )
        .await
        .unwrap();

        match stops {
            2 => assert!(matches!(result.outcome, Outcome::Succeeded(_))),
            _ => assert!(matches!(result.outcome, Outcome::Dead { .. })),
        }
    }

    Ok(())
}

struct Fail;

impl Handler<Build> for Fail {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        if cx.meta().attempt == 1 {
            panic!("handler failure");
        }

        Err(Error::from_kind(Kind::Unavailable))
    }
}

struct Warnings(Arc<AtomicUsize>);

impl<S: Subscriber> Layer<S> for Warnings {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if *event.metadata().level() == Level::WARN {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn slow_and_tenth_failure_warnings_are_each_emitted_once() -> Result<()> {
    let warnings = Arc::new(AtomicUsize::new(0));
    let subscriber = tracing_subscriber::registry().with(Warnings(warnings.clone()));
    // Another test thread can register the dead event first. Keep tracing from caching
    // that thread's empty default as the only subscriber for the entire process.
    let _other = tracing::Dispatch::new(tracing_subscriber::registry());
    let _guard = subscriber::set_default(subscriber);

    let slow = app(Hold(Arc::default()), DeliveryPolicy::default());
    enqueue(&slow, &slow.memory, 1);
    let worker = Settings::new(slow.clone());
    let mut running = Box::pin(drive(&worker, None));

    for (seconds, expected) in [(0, 0), (299, 0), (1, 1), (301, 1)] {
        time::advance(SECOND * seconds).await;
        assert!(poll!(&mut running).is_pending());
        task::yield_now().await;
        assert_eq!(warnings.load(Ordering::Relaxed), expected);
    }

    let failing = app(Fail, DeliveryPolicy::default());
    for attempt in 9..=11 {
        let mut job = failing.encode(Build { id: attempt }, None, Default::default())?;
        job.meta.attempt = attempt;
        failing.memory.enqueue(vec![job])?;
    }

    let worker = Settings::new(failing.clone());
    time::timeout(3 * SECOND, drive(&worker, None))
        .await
        .unwrap()?;

    assert_eq!(warnings.load(Ordering::Relaxed), 2);

    let dead = app(Fail, DeliveryPolicy::default().max_retries(0));
    enqueue(&dead, &dead.memory, 1);
    let done = time::timeout(SECOND, drive(&Settings::new(dead), None))
        .await
        .unwrap()?;

    assert_eq!(done[0].status, Status::Dead);
    assert_eq!(warnings.load(Ordering::Relaxed), 3);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_wall_clock_jump_expires_a_pending_handler() -> Result<()> {
    let mut routes = Routes::default();
    routes.register::<Build>(APP, Hold(Arc::default()), DeliveryPolicy::default())?;
    let clock = Arc::new(Time::default());
    let app = Dispatch::new("test", clock.clone(), routes);
    let mut job = app.encode(Build { id: 1 }, None, Default::default())?;
    job.expires_at = Some(UNIX_EPOCH + 60 * SECOND);
    app.memory.enqueue(vec![job])?;
    let worker = Settings::new(app.clone());

    let mut running = Box::pin(drive(&worker, None));
    assert!(poll!(&mut running).is_pending());
    task::yield_now().await;

    clock.advance(60 * SECOND);
    let done = time::timeout(2 * SECOND, running).await.unwrap()?;

    assert_eq!(done[0].status, Status::Expired);

    Ok(())
}

struct Cleanup {
    started: Arc<Notify>,
    cleaned: Arc<Notify>,
}

impl Handler<Build> for Cleanup {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        self.started.notify_one();
        cx.cancelled().await;
        task::yield_now().await;
        self.cleaned.notify_one();

        Err(Error::from_kind(Kind::Cancelled))
    }
}

#[tokio::test(start_paused = true)]
async fn journal_cancellation_waits_for_handler_cleanup() -> Result<()> {
    let started = Arc::new(Notify::new());
    let cleaned = Arc::new(Notify::new());
    let handler = Cleanup {
        started: started.clone(),
        cleaned: cleaned.clone(),
    };
    let app = app(handler, DeliveryPolicy::default());
    let store = Delayed::new(&app);
    let id = store.inner.enqueue(vec![app.encode(
        Build { id: 1 },
        None,
        Default::default(),
    )?])?[0]
        .id;
    let worker = Settings::new(app.clone());

    time::timeout(SECOND, async {
        let (result, ()) = tokio::join!(drive_with(&worker, Some(&store), None), async {
            started.notified().await;
            assert_eq!(
                app.driver
                    .journal
                    .cancel(id, time::Instant::now(), store.cancel(id))
                    .await
                    .unwrap(),
                Some(CancelDecision::Requested)
            );
            cleaned.notified().await;
        });

        assert_eq!(result.unwrap()[0].status, Status::Cancelled);
    })
    .await
    .unwrap();

    Ok(())
}
