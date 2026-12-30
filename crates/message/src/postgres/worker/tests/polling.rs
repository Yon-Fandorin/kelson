//! Checks the timeout and clock used to poll for the next ready delivery.

use std::time::Duration;

use sqlx::{PgConnection, query, query_scalar};
use tokio::time::{self, timeout};

use super::support::slots;
use crate::{
    Dispatcher, PgStore, Result,
    dispatch::Dispatch,
    journal::Backend,
    postgres::{attached::Attached, tests::fixture, transaction::begin},
    store::Store,
    tests::{Build, Ignore, SECOND, Time},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn dropping_next_ready_keeps_the_connection_timeout() -> Result<()> {
    fixture::installed(async |pool| {
        let w = Attached::new(PgStore::open(pool.clone()).await?.into());
        let mut tx = begin(&pool).await?;
        query("LOCK TABLE kelson_message.deliveries IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await?;

        async fn blocked_claim(db: &mut PgConnection, previous: i32) -> Result<i32> {
            loop {
                if let Some(pid) = query_scalar(
                    "SELECT pid FROM pg_locks WHERE NOT granted
                       AND relation='kelson_message.deliveries'::regclass
                       AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
                       AND pid<>$1",
                )
                .bind(previous)
                .fetch_optional(&mut *db)
                .await?
                {
                    return Ok(pid);
                }

                time::sleep(Duration::from_millis(10)).await;
            }
        }

        let pending = tokio::spawn(async move { w.next_ready(slots(1)).await });
        let pid = timeout(2 * SECOND, blocked_claim(&mut tx, 0)).await??;
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        time::pause();
        time::advance(31 * SECOND).await;
        time::resume();
        timeout(2 * SECOND, blocked_claim(&mut tx, pid)).await??;
        tx.rollback().await?;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn the_poll_delay_uses_the_dispatcher_clock_as_its_origin() -> Result<()> {
    fixture::installed(async |pool| {
        let mut app = Dispatcher::with_clock("jobs", Time::default());
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Build>(Ignore)?;
        app.send(Build { id: 1 }).await?;
        query(
            "UPDATE kelson_message.deliveries SET ready =
               (extract(epoch FROM clock_timestamp()) * 1000000000)::bigint + 30000000000",
        )
        .execute(&pool)
        .await?;

        let Some(Backend::Postgres(w)) = &Dispatch::of(&app).journal else {
            unreachable!()
        };

        let next = w.next_ready(slots(1)).await?.unwrap();
        let delay = next.wall.duration_since(app.wall_time())?;
        assert!((25 * SECOND..=30 * SECOND).contains(&delay));

        Ok(())
    })
    .await
}
