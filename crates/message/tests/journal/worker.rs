//! Exercises PostgreSQL worker leases, follow-up messages and group registration.

use std::{future::pending, sync::Arc, time::Duration};

use futures_util::poll;
use kelson_message::{
    CancelDecision, Cx, Dispatcher, Error, Handler, JobQuery, Kind, PgStore, Queue, Rejection,
    Result, Status,
    lifecycle::Lifecycle,
    rejection,
    sqlx::{query, query_scalar},
};
use tokio::{
    sync::Barrier,
    time::{self, timeout},
};

use crate::{
    fixture,
    reports::{Build, Built, Reports, Warm},
};

struct WaitForPeer(Arc<Barrier>);

impl Handler<Build> for WaitForPeer {
    async fn handle(&self, cx: &mut Cx, job: Build) -> Result<()> {
        self.0.wait().await;
        if job.month == 1 {
            cx.cancelled().await;

            return Ok(());
        }

        pending().await
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn renewal_signals_cancellation_but_stops_a_superseded_attempt() -> Result<()> {
    fixture::installed(async |pool| {
        let started = Arc::new(Barrier::new(3));
        let mut app = Dispatcher::new("worker");
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Build>(WaitForPeer(started.clone()))?;
        let mut peer = Dispatcher::new("peer");
        peer.journal(PgStore::open(pool.clone()).await?)?;
        let ids = app
            .send_all([Build { month: 1 }, Build { month: 2 }])
            .await?;
        let drain = tokio::spawn(async move { app.drain().await });
        started.wait().await;
        assert_eq!(peer.cancel(ids[0]).await?, CancelDecision::Requested);
        // Simulate a new owner taking the second lease before this worker renews.
        query(
            "UPDATE kelson_message.deliveries SET run = run + 1
               WHERE seq = (SELECT seq FROM kelson_message.messages WHERE id = $1)",
        )
        .bind(ids[1])
        .execute(&pool)
        .await?;
        time::pause();
        time::advance(Duration::from_secs(20)).await;
        time::resume();
        let done = timeout(Duration::from_secs(5), drain).await???;
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].meta.id, ids[0]);
        assert_eq!(done[0].status, Status::Succeeded);
        assert_eq!(peer.status(ids[1]).await?, Some(Status::Running));

        Ok(())
    })
    .await
}

struct Forward;

impl Handler<Warm> for Forward {
    async fn handle(&self, cx: &mut Cx, _: Warm) -> Result<()> {
        cx.publish(Built(1))
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn shutdown_waits_for_a_durable_follow_up_from_a_slow_memory_handler() -> Result<()> {
    struct Slow(Arc<Barrier>);

    impl Handler<Warm> for Slow {
        async fn handle(&self, cx: &mut Cx, _: Warm) -> Result<()> {
            self.0.wait().await;
            self.0.wait().await;

            cx.publish(Built(1))
        }
    }

    fixture::installed(async |pool| {
        let gate = Arc::new(Barrier::new(2));
        let mut service = Lifecycle::new();
        let mut app = Dispatcher::new("worker");
        app.lifecycle(service.handle())?;
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Warm>(Slow(gate.clone()))?;
        app.subscribe::<Built>("mail", Reports)?;
        service.mark_ready();

        let id = app.send(Warm).await?;
        let worker = app.worker().await?;
        let run = worker.run();
        tokio::pin!(run);
        tokio::select! {
            result = &mut run => panic!("early return: {result:?}"),
            _ = gate.wait() => {},
        }

        let drain = service.quiesce();
        assert!(poll!(&mut run).is_pending());
        time::pause();
        time::advance(Duration::from_secs(6)).await;
        time::resume();
        assert!(poll!(&mut run).is_pending());
        gate.wait().await;
        timeout(Duration::from_secs(2), run).await??;
        drain.wait().await;

        assert_eq!(app.status(id).await?, Some(Status::Succeeded));
        let count: i64 =
            query_scalar("SELECT count(*) FROM kelson_message.messages WHERE causation_id=$1")
                .bind(id)
                .fetch_one(&pool)
                .await?;
        assert_eq!(count, 1);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn memory_follow_ups_share_a_single_app_connection() -> Result<()> {
    fixture::installed(async |pool| {
        let single = fixture::single(&pool);
        let mut app = Dispatcher::new("worker");
        app.journal(PgStore::open(single.clone()).await?)?;
        app.handle::<Warm>(Forward)?;
        app.subscribe::<Built>("mail", Reports)?;
        let id = app.send(Warm).await?;

        let busy = single.acquire().await?;
        let mut drain = Box::pin(app.drain());
        assert!(
            timeout(Duration::from_millis(150), &mut drain)
                .await
                .is_err()
        );
        drop(busy);

        let done = timeout(Duration::from_secs(2), drain).await??;
        assert_eq!(done.len(), 2);
        assert!(done.iter().all(|d| d.status == Status::Succeeded));
        let event = done.iter().find(|d| d.queue == Queue::Journal).unwrap();
        assert_eq!(event.meta.causation_id, Some(id));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_sender_without_handlers_uses_the_workers_registered_group() -> Result<()> {
    fixture::installed(async |pool| {
        let mut sender = Dispatcher::new("web");
        sender.journal(PgStore::open(pool.clone()).await?)?;
        assert_eq!(sender.cx().send(Warm).unwrap_err().kind(), Kind::NotFound);
        let error = sender.send(Build { month: 1 }).await.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert_eq!(rejection(&error), Some(Rejection::NoHandler));
        assert!(
            error
                .to_string()
                .contains("exactly one group handles report.build v1")
        );

        let mut worker = Dispatcher::new("worker");
        worker.set_application_group("reports")?;
        worker.journal(PgStore::open(pool.clone()).await?)?;
        worker.handle::<Build>(Reports)?;
        worker.handle::<Warm>(Reports)?;
        let _ready = worker.worker().await?;

        let web = sender.clone();
        let sent = tokio::spawn(async move {
            let first = web.send(Build { month: 2 }).await?;
            let mut tx = pool.begin().await?;
            let second = web.send_in(&mut tx, Build { month: 3 }).await?;
            tx.commit().await?;

            Ok::<_, Error>([first, second])
        })
        .await??;
        assert_eq!(sender.jobs(JobQuery::new("reports")).await?.len(), 2);
        assert!(sender.drain().await?.is_empty());

        worker.drain().await?;
        for id in sent {
            assert_eq!(sender.status(id).await?, Some(Status::Succeeded));
        }

        Ok(())
    })
    .await
}
