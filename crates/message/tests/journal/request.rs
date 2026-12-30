//! Checks when deadlines and cancellation can withdraw a request's PostgreSQL writes.

use std::time::Duration;

use futures_util::poll;
use kelson_message::{
    Cx, DEFAULT_APPLICATION_GROUP, Handler, JobQuery, Kind, PgStore, Queue, Request, Result,
    lifecycle::Lifecycle,
    sqlx::{query, query_scalar},
};
use serde::{Deserialize, Serialize};
use tokio::{task::yield_now, time};

use crate::{
    fixture,
    reports::{Build, Reports, Warm, reports},
};

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.preview", response = ())]
pub struct Preview(pub u64);

impl Handler<Preview> for Reports {
    async fn handle(&self, cx: &mut Cx, Preview(delay): Preview) -> Result<()> {
        if delay > 0 {
            time::sleep(Duration::from_secs(delay)).await;
        }

        cx.send(Build { month: 1 })?;
        cx.send(Warm)?;

        Ok(())
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pool_wait_respects_the_admission_limit_and_the_request() -> Result<()> {
    fixture::installed(async |pool| {
        let single = fixture::single(&pool);
        let mut app = reports(PgStore::open(single.clone()).await?)?;
        app.handle::<Preview>(Reports)?;
        let mut service = Lifecycle::new();
        app.lifecycle(service.handle())?;
        service.mark_ready();
        let _ready = app.worker().await?;

        let held = single.acquire().await?;
        time::pause();
        assert_eq!(
            app.send(Build { month: 1 }).await.unwrap_err().kind(),
            Kind::Unavailable
        );
        assert_eq!(
            app.call(Preview(29)).await.unwrap_err().kind(),
            Kind::DeadlineExceeded
        );
        let mut waiting = Box::pin(app.call(Preview(0)));
        assert!(poll!(&mut waiting).is_pending());
        drop(service);
        assert_eq!(waiting.await.unwrap_err().kind(), Kind::Cancelled);

        time::resume();
        drop(held);
        assert!(
            app.jobs(JobQuery::new(DEFAULT_APPLICATION_GROUP))
                .await?
                .is_empty()
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn dropping_a_request_withdraws_only_a_waiting_write() -> Result<()> {
    fixture::installed(async |pool| {
        let single = fixture::single(&pool);
        let mut app = reports(PgStore::open(single.clone()).await?)?;
        app.handle::<Preview>(Reports)?;
        let log = app.record_history()?;
        let mut service = Lifecycle::new();
        app.lifecycle(service.handle())?;
        service.mark_ready();
        let _ready = app.worker().await?;

        let held = single.acquire().await?;
        let mut waiting = Box::pin(app.call(Preview(0)));
        assert!(poll!(&mut waiting).is_pending());
        drop(waiting);
        drop(held);
        assert!(
            app.jobs(JobQuery::new(DEFAULT_APPLICATION_GROUP))
                .await?
                .is_empty()
        );

        let mut lock = pool.begin().await?;
        query("LOCK TABLE kelson_message.messages IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *lock)
            .await?;
        let mut writing = Box::pin(app.call(Preview(0)));
        assert!(poll!(&mut writing).is_pending());
        while !query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM pg_locks WHERE
                relation = 'kelson_message.messages'::regclass
                AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
                AND NOT granted)",
        )
        .fetch_one(&pool)
        .await?
        {
            yield_now().await;
        }

        drop(writing);
        let drain = service.quiesce();
        lock.rollback().await?;
        drain.wait().await;

        let entries = log.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].queue(), Some(Queue::Journal));
        assert_eq!(entries[1].queue(), Some(Queue::Memory));
        assert_eq!(
            app.jobs(JobQuery::new(DEFAULT_APPLICATION_GROUP))
                .await?
                .len(),
            1
        );

        Ok(())
    })
    .await
}
