//! Checks timeouts and errors for operations on queued jobs.

use std::{path::Path, sync::Arc, task::Poll, time::Duration};

use futures_util::poll;
use kelson_message::{
    CommandId, DEFAULT_APPLICATION_GROUP, Dispatcher, JobQuery, Kind, Rejection, Replay, Result,
    SqliteStore, Status, Subscription, rejection,
};
use rusqlite::Connection;
use tempfile::tempdir;
use tokio::{sync::Notify, time};

use crate::{
    reports::{Build, Warm, reports},
    scenarios::WaitForCancellation,
};

fn lock(path: &Path) -> Result<Connection> {
    let db = Connection::open(path.join("data/journal.sqlite3"))?;
    db.execute_batch("BEGIN IMMEDIATE")?;

    Ok(db)
}

#[tokio::test]
async fn a_committed_cancellation_reaches_the_handler_without_a_waiting_caller() -> Result<()> {
    let dir = tempdir()?;
    let started = Arc::new(Notify::new());
    let mut app = Dispatcher::new("reports");
    app.journal(SqliteStore::open(dir.path()).await?)?;
    app.handle::<Build>(WaitForCancellation(started.clone()))?;
    let id = app.send(Build { month: 1 }).await?;
    let worker = app.clone();
    let drain = tokio::spawn(async move { worker.drain().await });
    time::timeout(Duration::from_secs(5), started.notified()).await?;

    // Wait for the worker to finish its next claim before queuing the cancellation.
    assert_eq!(
        app.cancel(CommandId::nil()).await.unwrap_err().kind(),
        Kind::NotFound
    );
    let db = lock(dir.path())?;
    let mut cancel = Box::pin(app.cancel(id));
    assert!(poll!(&mut cancel).is_pending());
    drop(db);
    // A later read on the same writer waits for the cancellation to commit.
    app.status(id).await?;
    drop(cancel);

    let done = time::timeout(Duration::from_secs(5), drain).await???;
    assert_eq!(done[0].status, Status::Cancelled);

    Ok(())
}

#[tokio::test]
async fn operator_requests_time_out_without_cancelling_the_job() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let app = reports(SqliteStore::open(&path).await?)?;
    let id = app.send(Build { month: 1 }).await?;
    let db = lock(&path)?;

    time::pause();
    let stale = Subscription::new("old", "report.ready", 1);
    let mut queries = Box::pin(async {
        tokio::join!(
            app.status(id),
            app.jobs(JobQuery::new(DEFAULT_APPLICATION_GROUP)),
            app.subscriptions(),
            app.cancel(id),
            app.retry_dead(DEFAULT_APPLICATION_GROUP, id),
            app.release_dead(DEFAULT_APPLICATION_GROUP, id),
            app.replay(&stale, Replay::new(1..=1)),
            app.remove_subscription(&stale)
        )
    });

    assert!(poll!(&mut queries).is_pending());
    time::advance(Duration::from_millis(5_010)).await;
    let result = poll!(&mut queries);
    time::resume();
    drop(db);

    let Poll::Ready((status, jobs, subs, cancel, retry, release, replay, remove)) = result else {
        panic!("queries still blocked");
    };

    for error in [
        status.unwrap_err(),
        jobs.unwrap_err(),
        subs.unwrap_err(),
        cancel.unwrap_err(),
        retry.unwrap_err(),
        release.unwrap_err(),
        replay.unwrap_err(),
        remove.unwrap_err(),
    ] {
        assert_eq!(error.kind(), Kind::Unavailable);
    }

    assert_eq!(app.status(id).await?, Some(Status::Pending));

    Ok(())
}

#[tokio::test]
async fn operators_distinguish_unknown_ids_from_jobs_without_a_blocked_key() -> Result<()> {
    let dir = tempdir()?;
    let mut app = reports(SqliteStore::open(dir.path().join("jobs")).await?)?;

    let error = app
        .journal(SqliteStore::open(dir.path().join("other")).await?)
        .unwrap_err();
    assert!(error.to_string().contains("journal"));

    let group = DEFAULT_APPLICATION_GROUP;
    let missing = CommandId::nil();
    for error in [
        app.cancel(missing).await.unwrap_err(),
        app.retry_dead(group, missing).await.unwrap_err(),
        app.release_dead(group, missing).await.unwrap_err(),
    ] {
        assert_eq!(error.kind(), Kind::NotFound);
        assert!(error.to_string().contains(&missing.to_string()));
    }

    for id in [app.send(Build { month: 1 }).await?, app.send(Warm).await?] {
        let error = app.release_dead(group, id).await.unwrap_err();
        assert_eq!(rejection(&error), Some(Rejection::NotBlocked));
    }

    Ok(())
}
