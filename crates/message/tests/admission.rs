//! Checks SQLite journal ownership and admission before and after the first write.

#![cfg(feature = "sqlite")]

use std::{
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
    thread,
    time::{Duration, Instant, SystemTime},
};

use futures_util::poll;
use kelson_message::{
    Clock, Command, Cx, DEFAULT_APPLICATION_GROUP, DeliveryPolicy, Dispatcher, Handler, JobQuery,
    Kind, Queue, Request, Result, SqliteStore, Status, Submission, SystemClock,
    lifecycle::Lifecycle,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tempfile::tempdir;
use tokio::{runtime::Builder, sync::Notify, task::yield_now, time};

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.preview", response = ())]
struct Preview(u64);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build")]
struct Build;

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "cache.warm", durable = false)]
struct Warm;

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.nested", response = ())]
struct Nested;

struct Reports;

impl Handler<Nested> for Reports {
    async fn handle(&self, cx: &mut Cx, _: Nested) -> Result<()> {
        cx.call(Preview(0)).await
    }
}

impl Handler<Preview> for Reports {
    async fn handle(&self, cx: &mut Cx, Preview(delay): Preview) -> Result<()> {
        cx.send(Build)?;
        cx.send(Warm)?;
        if delay > 0 {
            time::sleep(Duration::from_secs(delay)).await;
        }

        Ok(())
    }
}

impl Handler<Build> for Reports {
    async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
        Ok(())
    }
}

impl Handler<Warm> for Reports {
    async fn handle(&self, _: &mut Cx, _: Warm) -> Result<()> {
        Ok(())
    }
}

async fn configure(app: &mut Dispatcher, path: &Path) -> Result<()> {
    app.journal(SqliteStore::open(path).await?)?;
    app.handle::<Preview>(Reports)?;
    app.handle::<Build>(Reports)?;
    app.handle::<Warm>(Reports)?;

    Ok(())
}

fn lock(path: &Path) -> Result<Connection> {
    let db = Connection::open(path.join("data/journal.sqlite3"))?;
    db.execute_batch("BEGIN IMMEDIATE")?;

    Ok(db)
}

#[tokio::test]
async fn a_clone_of_a_store_has_one_dispatcher_owner() -> Result<()> {
    let dir = tempdir()?;
    let store = SqliteStore::open(dir.path().join("jobs")).await?;
    let mut first = Dispatcher::new("first");
    first.journal(store.clone())?;
    let shared = first.clone();
    drop(first);

    let mut second = Dispatcher::new("second");
    let error = second.journal(store.clone()).unwrap_err();

    assert_eq!(error.kind(), Kind::FailedPrecondition);
    assert!(error.to_string().contains("clone the same Dispatcher"));

    drop(shared);
    second.journal(store)?;

    Ok(())
}

#[tokio::test]
async fn a_missing_journal_can_be_attached_after_rejecting_submit_once() -> Result<()> {
    let dir = tempdir()?;
    let mut app = Dispatcher::new("reports");
    app.handle::<Build>(Reports)?;

    let error = app
        .submit_once(Build, Submission::new("reports", "one"))
        .await
        .unwrap_err();

    assert!(error.to_string().contains("journal"));
    app.journal(SqliteStore::open(dir.path().join("jobs")).await?)?;

    Ok(())
}

#[tokio::test]
async fn first_use_has_a_five_second_limit() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let mut app = Dispatcher::new("reports");
    configure(&mut app, &path).await?;
    let db = lock(&path)?;

    time::pause();
    let mut first = Box::pin(app.send(Build));
    assert!(poll!(&mut first).is_pending());
    time::advance(Duration::from_millis(5_010)).await;
    let result = poll!(&mut first);
    time::resume();
    drop(db);

    assert!(matches!(result, Poll::Ready(Err(e)) if e.kind() == Kind::Unavailable));

    Ok(())
}

#[tokio::test]
async fn dropping_a_waiting_caller_withdraws_both_outputs() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let mut app = Dispatcher::new("reports");
    configure(&mut app, &path).await?;
    let _worker = app.worker().await?;
    let db = lock(&path)?;

    let mut call = Box::pin(app.call(Preview(0)));
    assert!(poll!(&mut call).is_pending());
    drop(call);
    drop(db);

    assert!(app.drain().await?.is_empty());

    Ok(())
}

#[tokio::test]
async fn handler_time_counts_toward_the_deadline_while_waiting_for_the_writer() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let mut app = Dispatcher::new("reports");
    configure(&mut app, &path).await?;
    let _worker = app.worker().await?;
    let db = lock(&path)?;

    time::pause();
    let mut call = Box::pin(app.call(Preview(29)));
    assert!(poll!(&mut call).is_pending());
    time::advance(Duration::from_millis(29_010)).await;
    assert!(poll!(&mut call).is_pending());
    time::advance(Duration::from_secs(2)).await;
    let result = poll!(&mut call);
    time::resume();
    drop(db);

    assert!(matches!(result, Poll::Ready(Err(e)) if e.kind() == Kind::DeadlineExceeded));
    assert!(app.drain().await?.is_empty());

    Ok(())
}

#[tokio::test]
async fn the_writer_checks_cancellation_even_if_the_caller_is_not_polled() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let mut app = Dispatcher::new("reports");
    let mut service = Lifecycle::new();
    app.lifecycle(service.handle())?;
    configure(&mut app, &path).await?;
    service.mark_ready();
    let _worker = app.worker().await?;
    let db = lock(&path)?;

    let mut call = Box::pin(app.call(Preview(0)));
    assert!(poll!(&mut call).is_pending());
    drop(service);
    drop(db);

    assert!(
        app.jobs(JobQuery::new(DEFAULT_APPLICATION_GROUP))
            .await?
            .is_empty()
    );
    assert_eq!(call.await.unwrap_err().kind(), Kind::Cancelled);

    Ok(())
}

struct Parent(Arc<Notify>);

impl Handler<Warm> for Parent {
    async fn handle(&self, cx: &mut Cx, _: Warm) -> Result<()> {
        self.0.notify_one();

        cx.call(Preview(0)).await
    }
}

#[tokio::test]
async fn a_parent_timeout_cannot_leave_a_child_submission_behind() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let mut app = Dispatcher::new("reports");
    app.journal(SqliteStore::open(&path).await?)?;
    let entered = Arc::new(Notify::new());
    app.set_policy::<Warm>(
        DeliveryPolicy::default()
            .max_retries(0)
            .attempt_timeout(Some(Duration::from_millis(120))),
    )?;
    app.handle::<Warm>(Parent(entered.clone()))?;
    app.handle::<Preview>(Reports)?;
    app.handle::<Build>(Reports)?;
    let id = app.send(Warm).await?;
    let db = lock(&path)?;

    time::pause();
    let mut drain = Box::pin(app.drain());
    tokio::select! {
        () = entered.notified() => {},
        result = &mut drain => panic!("parent did not start: {result:?}"),
    }

    time::advance(Duration::from_millis(250)).await;
    yield_now().await;
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(app.status(id).await?, Some(Status::Dead));
    time::resume();
    drop(db);

    assert_eq!(drain.await?.len(), 1);
    assert!(
        app.jobs(JobQuery::new(DEFAULT_APPLICATION_GROUP))
            .await?
            .is_empty()
    );

    Ok(())
}

struct BlockWriter {
    armed: AtomicBool,
    barrier: Barrier,
}

impl Clock for BlockWriter {
    fn now(&self) -> Instant {
        SystemClock.now()
    }

    fn wall_time(&self) -> SystemTime {
        if thread::current().name() == Some("kelson-sqlite")
            && self.armed.swap(false, Ordering::Relaxed)
        {
            self.barrier.wait();
            self.barrier.wait();
        }

        SystemTime::now()
    }

    fn sleep_until(&self, until: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        SystemClock.sleep_until(until)
    }
}

#[tokio::test]
async fn a_started_commit_keeps_the_permit_and_completes_both_outputs() -> Result<()> {
    let dir = tempdir()?;
    let clock = Arc::new(BlockWriter {
        armed: AtomicBool::new(false),
        barrier: Barrier::new(2),
    });
    let mut app = Dispatcher::with_clock("reports", clock.clone());
    let mut service = Lifecycle::new();
    app.lifecycle(service.handle())?;
    configure(&mut app, &dir.path().join("jobs")).await?;
    app.handle::<Nested>(Reports)?;
    let log = app.record_history()?;
    service.mark_ready();
    let _worker = app.worker().await?;

    clock.armed.store(true, Ordering::Relaxed);
    let mut call = Box::pin(app.call(Nested));
    assert!(poll!(&mut call).is_pending());
    clock.barrier.wait();
    drop(call);

    let closing = service.quiesce();
    let mut drain = Box::pin(closing.wait());
    let pending = poll!(&mut drain).is_pending();
    clock.barrier.wait();

    assert!(pending);
    drain.await;

    let entries = log.entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].queue(), Some(Queue::Journal));
    assert_eq!(entries[1].queue(), Some(Queue::Memory));

    Ok(())
}

#[test]
#[should_panic(expected = "timers")]
fn journal_admission_requires_the_tokio_time_driver() {
    Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let dir = tempdir().unwrap();
            let mut app = Dispatcher::new("reports");
            configure(&mut app, &dir.path().join("jobs")).await.unwrap();
            app.send(Build).await.unwrap();
        });
}
