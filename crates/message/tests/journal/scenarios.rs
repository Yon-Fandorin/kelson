//! Each backend runs these scenarios with its own store.

use std::{
    num::NonZeroU64,
    sync::{Arc, Mutex},
    time::Duration,
};

use kelson_message::{
    Cx, DEFAULT_APPLICATION_GROUP, Dispatcher, Error, Handler, JobQuery, Journal, Kind, Queue,
    Rejection, Replay, Result, Retention, Status, Submission, Submitted, Subscription,
    lifecycle::Lifecycle, rejection,
};
use tokio::{sync::Notify, task::yield_now, time::timeout};

use crate::reports::{Build, Built, Reports, Warm, reports};

pub async fn retained_key<S: Into<Journal>>(
    store: S,
    reopen: impl AsyncFn() -> Result<S>,
) -> Result<()> {
    let sub = Submission::new("report", "may")
        .fingerprint(vec![5])
        .if_below(NonZeroU64::MIN);
    let id = {
        let app = reports(store)?;
        assert!(
            !app.subscriptions()
                .await?
                .iter()
                .any(|info| info.subscription.topic == "cache.warm")
        );
        let mut mixed = app.cx();
        let job = mixed.send(Build { month: 7 })?;
        let warm = mixed.send(Warm)?;
        assert_eq!(
            mixed
                .commit_if_below(NonZeroU64::MIN)
                .await
                .unwrap_err()
                .kind(),
            Kind::FailedPrecondition
        );
        assert_eq!(app.status(job).await?, None);
        assert_eq!(app.status(warm).await?, None);
        let receipt = app.submit_once(Build { month: 5 }, sub.clone()).await?;
        assert!(matches!(receipt, Submitted::Inserted(_)));

        let mut cx = app.cx();
        cx.send(Build { month: 6 })?;
        assert_eq!(
            cx.commit_if_below(NonZeroU64::MIN)
                .await
                .unwrap_err()
                .kind(),
            Kind::Unavailable
        );

        receipt.id()
    };

    let mut app = reports(reopen().await?)?;
    let log = app.record_history()?;
    let receipt = app.submit_once(Build { month: 5 }, sub).await?;
    assert_eq!(receipt, Submitted::Existing(id));
    assert_eq!(receipt.id(), id);
    assert!(log.entries().is_empty());

    let done = app.drain().await?;
    assert_eq!(done.len(), 3);
    assert_eq!(app.status(id).await?, Some(Status::Succeeded));

    let entries = log.entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].queue(), Some(Queue::Journal));
    assert_eq!(entries[0].meta.seq, Some(2));
    assert_eq!(entries[0].meta.causation_id, Some(id));
    assert_eq!(entries[0].decode::<Built>()?.0, 5);
    assert_eq!(entries[1].queue(), Some(Queue::Memory));
    assert_eq!(entries[1].meta.seq, Some(1));
    assert!(entries[1].is::<Warm>());

    assert_eq!(log.deliveries().len(), 3);
    let jobs = app.jobs(JobQuery::new(DEFAULT_APPLICATION_GROUP)).await?;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, id);

    Ok(())
}

pub async fn retry_dead(store: impl Into<Journal>) -> Result<()> {
    let mut app = reports(store)?;
    let log = app.record_history()?;
    let ids = app
        .send_all([Build { month: 0 }, Build { month: 0 }])
        .await?;

    assert_eq!(app.drain().await?.len(), 1);
    assert_eq!(log.entries().len(), 2);

    let group = DEFAULT_APPLICATION_GROUP;
    let page = app
        .jobs(JobQuery::new(group).status(Status::Dead).limit(1))
        .await?;
    assert!(page[0].blocks_key);
    let failed = &log.deliveries()[0];
    assert_eq!(page[0].last_error, failed.error);
    assert_eq!(
        page[0].last_error.as_ref().unwrap().contexts,
        ["missing month"]
    );
    assert_eq!(
        app.jobs(JobQuery::new(group).after(page[0].seq)).await?[0].id,
        ids[1]
    );

    let error = app.retry_dead(group, ids[1]).await.unwrap_err();
    assert_eq!(rejection(&error), Some(Rejection::NotDead));

    app.retry_dead(group, ids[0]).await?;
    let done = app.drain().await?;
    assert_eq!(done[0].meta.id, ids[0]);
    assert_eq!(done[0].meta.attempt, 2);
    assert_eq!(app.status(ids[1]).await?, Some(Status::Dead));

    app.release_dead(group, ids[1]).await?;
    assert_eq!(log.entries().len(), 4);

    Ok(())
}

pub async fn replay<S: Into<Journal>>(store: S, reopen: impl AsyncFn() -> Result<S>) -> Result<()> {
    let mail = Subscription::new("mail", "report.built", 1);
    {
        let mut app = Dispatcher::new("publisher");
        app.journal(store)?;
        app.publish(Built(4)).await?;
    }

    {
        let app = reports(reopen().await?)?;
        assert!(app.drain().await?.is_empty());
        assert!(app.remove_subscription(&mail).await.is_err());
        assert_eq!(app.replay(&mail, Replay::new(1..=1)).await?, 1);
        assert_eq!(app.drain().await?.len(), 1);
        assert_eq!(app.replay(&mail, Replay::new(1..=1)).await?, 0);
        assert_eq!(
            app.replay(&mail, Replay::new(1..=1).include_finished())
                .await?,
            1
        );
    }

    let mut app = Dispatcher::new("publisher");
    app.journal(reopen().await?)?;
    app.publish(Built(5)).await?;
    assert!(app.drain().await?.is_empty());

    let old = app
        .subscriptions()
        .await?
        .into_iter()
        .find(|s| s.subscription == mail)
        .unwrap();
    assert_eq!(old.pending, 2);
    assert!(old.oldest.is_some());

    assert_eq!(app.remove_subscription(&mail).await?, 2);
    assert!(app.jobs(JobQuery::new("mail")).await?.is_empty());

    Ok(())
}

pub async fn cleanup(store: impl Into<Journal>) -> Result<()> {
    let mut app = Dispatcher::new("reports");
    let mut service = Lifecycle::new();
    app.lifecycle(service.handle())?;
    app.journal(store)?;
    app.handle::<Build>(Reports)?;
    service.mark_ready();

    let mut cx = app.cx();
    for n in 0..1000 {
        cx.publish(Built(n))?;
    }

    let id = cx.send(Build { month: 0 })?;
    cx.commit().await?;

    let _decision = app.cancel(id).await?;
    let worker = app
        .worker()
        .await?
        .retention(Retention::new(Duration::ZERO, Duration::ZERO));
    let run = tokio::spawn(async move { worker.run().await });
    timeout(Duration::from_secs(5), async {
        while app.status(id).await?.is_some() {
            yield_now().await;
        }

        Ok::<_, Error>(())
    })
    .await
    .unwrap()?;

    let drain = service.quiesce();
    run.await??;
    drain.wait().await;

    Ok(())
}

pub struct WaitForCancellation(pub Arc<Notify>);

impl Handler<Build> for WaitForCancellation {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        self.0.notify_one();
        cx.cancelled().await;

        Err(Error::from_kind(Kind::Cancelled))
    }
}

pub async fn interrupted<S: Into<Journal>>(
    store: S,
    reopen: impl AsyncFn() -> Result<S>,
) -> Result<()> {
    let id = {
        let mut app = Dispatcher::new("reports");
        let mut service = Lifecycle::new();
        let started = Arc::new(Notify::new());
        app.lifecycle(service.handle())?;
        app.journal(store)?;
        app.handle::<Build>(WaitForCancellation(started.clone()))?;
        service.mark_ready();

        let id = app.send(Build { month: 1 }).await?;
        let (done, ()) = timeout(Duration::from_secs(5), async {
            tokio::join!(app.drain(), async {
                started.notified().await;
                drop(service);
            })
        })
        .await?;

        assert_eq!(app.status(id).await?, Some(Status::Pending));
        assert!(done?.is_empty());

        id
    };

    let app = reports(reopen().await?)?;
    let done = app.drain().await?;
    let resumed = done.iter().find(|d| d.meta.id == id).unwrap();
    assert_eq!(resumed.meta.attempt, 1);
    assert_eq!(resumed.status, Status::Succeeded);

    Ok(())
}

struct Stop(Mutex<Option<Lifecycle>>);

impl Handler<Build> for Stop {
    async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
        drop(self.0.lock().unwrap_or_else(|e| e.into_inner()).take());

        Ok(())
    }
}

pub async fn shutdown<S: Into<Journal>>(
    store: S,
    reopen: impl AsyncFn() -> Result<S>,
) -> Result<()> {
    {
        let mut app = Dispatcher::new("reports");
        let mut service = Lifecycle::new();
        app.lifecycle(service.handle())?;
        app.journal(store)?;
        service.mark_ready();
        app.handle::<Build>(Stop(Mutex::new(Some(service))))?;
        let ids = app.send_all((1..=12).map(|month| Build { month })).await?;
        let done = app.drain().await?;
        assert_eq!(done.len(), 1);
        for id in ids {
            if id != done[0].meta.id {
                assert_eq!(app.status(id).await?, Some(Status::Pending));
            }
        }
    }

    let app = reports(reopen().await?)?;
    let done = app.drain().await?;
    assert_eq!(done.len(), 33);
    assert!(done.iter().all(|d| d.meta.attempt == 1));

    Ok(())
}
