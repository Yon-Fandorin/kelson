//! Checks journal subscriptions after the handlers change, and the hourly check that warns about
//! subscriptions without a handler.

use std::{sync::Arc, time::Duration};

use futures_util::poll;
use kelson_message::{
    Command, Cx, Dispatcher, Event as MessageEvent, Handler, Kind, Queue, Result, Retention,
    SqliteStore, Status, Subscription, lifecycle::Lifecycle,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tempfile::tempdir;
use tokio::{
    sync::Notify,
    task::yield_now,
    time::{sleep, timeout},
};
use tracing::{Event, Level, Subscriber, subscriber};
use tracing_subscriber::{
    Layer,
    layer::{Context, SubscriberExt},
    registry,
};

use super::fixture::{Manual, Reports, Slow};

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "reports.discard")]
struct Discard;

impl Handler<Discard> for Reports {
    async fn handle(&self, _: &mut Cx, _: Discard) -> Result<()> {
        Ok(())
    }
}

struct Missing(Arc<Notify>);

impl<S: Subscriber> Layer<S> for Missing {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let info = event.metadata();
        if *info.level() == Level::WARN
            && ["group", "topic", "version", "pending", "oldest", "seen"]
                .iter()
                .all(|field| info.fields().field(field).is_some())
        {
            self.0.notify_one();
        }
    }
}

#[derive(MessageEvent, Serialize, Deserialize)]
#[event(topic = "reports.ready")]
struct Saved;

#[derive(MessageEvent, Serialize, Deserialize)]
#[event(topic = "reports.ready", durable = false)]
struct Local;

impl Handler<Saved> for Reports {
    async fn handle(&self, _: &mut Cx, _: Saved) -> Result<()> {
        Ok(())
    }
}

impl Handler<Local> for Reports {
    async fn handle(&self, _: &mut Cx, _: Local) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_memory_event_does_not_wait_for_journal_registration() -> Result<()> {
    let dir = tempdir()?;
    let mut app = Dispatcher::new("reports");
    app.journal(SqliteStore::open(dir.path()).await?)?;
    app.handle::<Local>(Reports)?;
    let db = Connection::open(dir.path().join("data/journal.sqlite3"))?;
    db.execute_batch("BEGIN IMMEDIATE")?;

    timeout(Duration::from_secs(1), app.publish(Local)).await??;
    drop(db);
    let done = app.drain().await?;
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].queue, Queue::Memory);

    Ok(())
}

#[tokio::test]
async fn switching_to_memory_keeps_the_old_subscription_active() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    {
        let mut app = Dispatcher::new("old");
        app.journal(SqliteStore::open(&path).await?)?;
        app.subscribe::<Saved>("mail", Reports)?;
        app.publish(Saved).await?;
    }

    let warning = Arc::new(Notify::new());
    let _guard = subscriber::set_default(registry().with(Missing(warning.clone())));
    let mut app = Dispatcher::new("new");
    app.journal(SqliteStore::open_existing(&path).await?)?;
    app.subscribe::<Local>("mail", Reports)?;
    app.subscribe::<Local>("cache", Reports)?;
    app.handle::<Local>(Reports)?;

    app.publish(Local).await?;
    let list = app.subscriptions().await?;

    assert_eq!(list.len(), 1);
    assert_eq!(list[0].pending, 1);
    assert!(poll!(Box::pin(warning.notified())).is_pending());

    let old = Subscription::new("mail", "reports.ready", 1);
    assert_eq!(
        app.remove_subscription(&old).await.unwrap_err().kind(),
        Kind::FailedPrecondition
    );

    let done = app.drain().await?;

    assert_eq!(done.len(), 4);
    assert_eq!(done.iter().filter(|d| d.queue == Queue::Journal).count(), 1);
    assert!(done.iter().all(|d| d.status == Status::Succeeded));

    Ok(())
}

#[tokio::test]
async fn a_missing_subscription_warns_at_startup_and_an_hour_later() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    {
        let mut app = Dispatcher::new("old");
        app.journal(SqliteStore::open(&path).await?)?;
        app.handle::<Slow>(Reports)?;
        app.send(Slow { clock: None }).await?;
    }

    let warning = Arc::new(Notify::new());
    let _guard = subscriber::set_default(registry().with(Missing(warning.clone())));
    let mut service = Lifecycle::new();
    let clock = Manual::start();
    let mut app = Dispatcher::with_clock("new", clock.clone());
    app.lifecycle(service.handle())?;
    app.journal(SqliteStore::open_existing(&path).await?)?;
    app.handle::<Discard>(Reports)?;
    service.mark_ready();
    let worker = app
        .worker()
        .await?
        .retention(Retention::new(Duration::ZERO, Duration::MAX));
    let wait = Duration::from_secs(30);

    let run = tokio::spawn(async move { worker.run().await });

    timeout(wait, warning.notified()).await.unwrap();
    timeout(wait, clock.hourly.notified()).await.unwrap();

    let id = app.send_after(Discard, Duration::from_hours(2)).await?;
    let _decision = app.cancel(id).await?;
    assert_eq!(app.status(id).await?, Some(Status::Cancelled));

    clock.advance(3600);
    timeout(wait, warning.notified()).await.unwrap();
    timeout(wait, async {
        while app.status(id).await.unwrap().is_some() {
            yield_now().await;
        }
    })
    .await
    .unwrap();

    let drain = service.quiesce();
    run.await??;
    drain.wait().await;

    Ok(())
}

#[tokio::test]
async fn a_locked_journal_during_the_hourly_check_does_not_stop_the_worker() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let mut service = Lifecycle::new();
    let clock = Manual::start();
    let mut app = Dispatcher::with_clock("reports", clock.clone());
    app.lifecycle(service.handle())?;
    app.journal(SqliteStore::open(&path).await?)?;
    app.handle::<Discard>(Reports)?;
    service.mark_ready();
    let worker = app.worker().await?;

    let run = tokio::spawn(async move { worker.run().await });

    let wait = Duration::from_secs(30);
    timeout(wait, clock.hourly.notified()).await.unwrap();

    let db = Connection::open(path.join("data/journal.sqlite3"))?;
    db.execute_batch("BEGIN IMMEDIATE")?;
    clock.advance(3600);
    // The check gives up after five seconds of real time.
    sleep(Duration::from_millis(5500)).await;
    assert!(!run.is_finished());
    drop(db);

    let id = app.send(Discard).await?;
    timeout(wait, async {
        while app.status(id).await.unwrap() != Some(Status::Succeeded) {
            yield_now().await;
        }
    })
    .await
    .unwrap();

    let drain = service.quiesce();
    run.await??;
    drain.wait().await;

    Ok(())
}
