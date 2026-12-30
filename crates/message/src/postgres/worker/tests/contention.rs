//! Checks that a blocked key keeps its turn without delaying unrelated completions.

use std::time::Duration;

use sqlx::{query, raw_sql};
use tokio::time::{self, timeout};

use super::support::{retry_key, two_waiters};
use crate::{
    Dispatcher, Error, PgStore, Result, Status,
    lifecycle::Lifecycle,
    postgres::{
        lock,
        tests::{fixture, support::waiting},
    },
    tests::{Build, Ignore, SECOND},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn completion_keeps_its_place_behind_two_senders_on_the_same_key() -> Result<()> {
    fixture::installed(async |pool| {
        let mut app = Dispatcher::new("jobs");
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Build>(Ignore)?;
        let job = app.send(Build { id: 1 }).await?;

        let mut first = pool.begin().await?;
        app.send_in(&mut first, Build { id: 1 }).await?;
        let mut second = pool.begin().await?;
        let send = async {
            app.send_in(&mut second, Build { id: 1 }).await?;
            retry_key(&mut second, None).await?;
            second.commit().await?;

            Ok::<_, Error>(())
        };

        let work = async {
            // Queue the second sender before starting the worker, then let both advance.
            waiting(&mut first, lock::KEY).await?;
            let release = async {
                two_waiters(&mut first).await?;
                first.commit().await?;

                Ok::<_, Error>(())
            };

            let (done, ()) = tokio::try_join!(app.drain(), release)?;
            assert_eq!(done.len(), 3);
            assert_eq!(done[0].meta.id, job);
            assert!(done.iter().all(|d| d.status == Status::Succeeded));

            Ok::<_, Error>(())
        };

        timeout(5 * SECOND, async { tokio::try_join!(send, work) }).await??;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_locked_key_does_not_block_later_batches() -> Result<()> {
    fixture::installed(async |pool| {
        let mut service = Lifecycle::new();
        let mut app = Dispatcher::new("jobs");
        app.lifecycle(service.handle())?;
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Build>(Ignore)?;
        service.mark_ready();
        let blocked = app.send_all((1..=5).map(|id| Build { id })).await?;
        let mut lock = pool.begin().await?;
        for id in 1..=5 {
            app.send_in(&mut lock, Build { id }).await?;
        }

        let runner = app.worker().await?;
        let submit = async {
            let first = retry_key(&mut lock, None).await?;
            retry_key(&mut lock, Some(first)).await?;
            for id in 6..=8 {
                let job = app.send(Build { id }).await?;
                while app.status(job).await? != Some(Status::Succeeded) {
                    time::sleep(Duration::from_millis(10)).await;
                }
            }

            for &job in &blocked {
                assert_eq!(app.status(job).await?, Some(Status::Running));
            }

            lock.rollback().await?;
            service.quiesce().wait().await;

            Ok::<_, Error>(())
        };

        timeout(6 * SECOND, async { tokio::try_join!(runner.run(), submit) }).await??;

        for job in blocked {
            assert_eq!(app.status(job).await?, Some(Status::Succeeded));
        }

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_new_completion_does_not_wait_for_a_deferred_write() -> Result<()> {
    fixture::installed(async |pool| {
        let mut app = Dispatcher::new("jobs");
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Build>(Ignore)?;
        let first = app.send(Build { id: 1 }).await?;

        // Defer the first result, then hold its retry until the second result commits.
        raw_sql(
            "CREATE FUNCTION hold_retry() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
               IF current_setting('lock_timeout')::interval <= interval '100ms' THEN
                 RAISE lock_not_available;
               END IF;
               SET LOCAL lock_timeout = 0;
               PERFORM pg_advisory_xact_lock(5,1);
               RETURN NEW;
             END $$;
             CREATE TRIGGER hold_retry BEFORE UPDATE OF finished ON kelson_message.deliveries
             FOR EACH ROW WHEN (NEW.seq=1 AND NEW.finished IS NOT NULL)
             EXECUTE FUNCTION hold_retry()",
        )
        .execute(&pool)
        .await?;

        let mut lock = pool.begin().await?;
        query("SELECT pg_advisory_xact_lock(5,1)")
            .execute(&mut *lock)
            .await?;

        let submit = async {
            waiting(&mut lock, 5).await?;
            let next = app.send(Build { id: 2 }).await?;
            while app.status(next).await? != Some(Status::Succeeded) {
                time::sleep(Duration::from_millis(10)).await;
            }

            assert_eq!(app.status(first).await?, Some(Status::Running));
            lock.rollback().await?;

            Ok::<_, Error>(())
        };

        let (done, ()) =
            timeout(5 * SECOND, async { tokio::try_join!(app.drain(), submit) }).await??;
        assert_eq!(done.len(), 2);
        assert_eq!(done.iter().filter(|d| d.meta.id == first).count(), 1);

        Ok(())
    })
    .await
}
