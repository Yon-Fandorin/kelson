//! Checks which writes can retry and when they must stop.

use std::time::Duration;

use sqlx::{AssertSqlSafe, PgConnection, PgPool, query, query_scalar};
use tokio::{
    sync::Barrier,
    time::{self, Instant, sleep},
};

use super::super::{Policy, write};
use crate::{
    Kind, Result,
    postgres::{
        tests::{fixture, support::empty},
        transaction::begin,
    },
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn worker_retries_transient_errors() -> Result<()> {
    empty(async |pool| {
        let single = fixture::single(&pool);

        for code in [
            "53100", "25006", "08006", "08003", "08P01", "57014", "25P03", "57P05", "53200",
            "58030", "57P01",
        ] {
            let mut failed = None;
            write(
                || &single,
                Policy::Worker(None),
                code,
                async |db, code| {
                    let pid: i32 = query_scalar("SELECT pg_backend_pid()")
                        .fetch_one(&mut *db)
                        .await?;
                    if let Some(previous) = failed {
                        if code == "25006" {
                            assert_ne!(pid, previous);
                        }
                    } else {
                        failed = Some(pid);
                        query(AssertSqlSafe(format!(
                            "DO $$ BEGIN RAISE SQLSTATE '{code}'; END $$"
                        )))
                        .execute(db)
                        .await?;
                    }

                    Ok(())
                },
            )
            .await?;
        }

        let error = write(
            || &single,
            Policy::Admission(Instant::now(), None),
            &(),
            async |db, _| {
                query("DO $$ BEGIN RAISE SQLSTATE '25006'; END $$")
                    .execute(db)
                    .await?;

                Ok(())
            },
        )
        .await
        .unwrap_err();

        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(error.to_string().contains("25006"));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn deadlock_restarts_the_whole_transaction() -> Result<()> {
    empty(async |pool| {
        let barrier = Barrier::new(2);
        let race = async |first: i64, second: i64| {
            let mut attempts = 0;

            write(
                || &pool,
                Policy::Worker(None),
                &(),
                async |db, _| {
                    attempts += 1;
                    query("SELECT pg_advisory_xact_lock($1)")
                        .bind(first)
                        .execute(&mut *db)
                        .await?;
                    if attempts == 1 {
                        barrier.wait().await;
                    }

                    query("SELECT pg_advisory_xact_lock($1)")
                        .bind(second)
                        .execute(db)
                        .await?;

                    Ok(attempts)
                },
            )
            .await
        };

        let (a, b) = tokio::try_join!(race(1, 2), race(2, 1))?;
        assert_eq!(a + b, 3);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn admission_deadline_and_serialization_failure() -> Result<()> {
    empty(async |pool| {
        let mut attempts = 0;
        write(
            || &pool,
            Policy::Admission(Instant::now(), None),
            &(),
            async |db, _| {
                attempts += 1;
                if attempts == 1 {
                    query("DO $$ BEGIN RAISE serialization_failure; END $$")
                        .execute(db)
                        .await?;
                }

                Ok(())
            },
        )
        .await?;

        assert_eq!(attempts, 2);

        let mut held = begin(&pool).await?;
        query("SELECT pg_advisory_xact_lock(1)")
            .execute(&mut *held)
            .await?;

        let started = Instant::now() - Duration::from_millis(4600);
        let error = write(|| &pool, Policy::Admission(started, None), &(), async |db, _| {
            let ms: i32 = query_scalar("SELECT setting::int FROM pg_settings WHERE name = 'lock_timeout'")
                .fetch_one(&mut *db).await?;
            assert!((1..=300).contains(&ms), "lock timeout was {ms} ms");
            query("SELECT pg_advisory_xact_lock(1)").execute(db).await?;

            Ok(())
        })
        .await
        .unwrap_err();

        assert_eq!(error.kind(), Kind::Unavailable);
        assert!(error.to_string().contains("55P03"));

        let waiting: i64 = query_scalar(
            "SELECT count(*) FROM pg_stat_activity WHERE pg_backend_pid() = ANY(pg_blocking_pids(pid))"
        ).fetch_one(&mut *held).await?;
        assert_eq!(waiting, 0);

        Ok(())
    })
    .await
}

#[tokio::test]
async fn writes_with_borrowed_inputs_are_send() {
    async fn operation(_: &mut PgConnection, input: &str) -> Result<usize> {
        Ok(input.len())
    }

    fn send(_: impl Future + Send) {}

    let pool = PgPool::connect_lazy("postgres://localhost").unwrap();
    let input = String::from("test");

    send(write(
        || &pool,
        Policy::Worker(None),
        input.as_str(),
        operation,
    ));
    send(write(
        || &pool,
        Policy::Worker(None),
        &input,
        async |db, value| operation(db, value).await,
    ));
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn stalled_worker_reconnects() -> Result<()> {
    empty(async |pool| {
        let single = fixture::single(&pool);

        let mut previous = None;

        write(
            || &single,
            Policy::Worker(None),
            &(),
            async |db, _| {
                let pid: i32 = query_scalar("SELECT pg_backend_pid()")
                    .fetch_one(db)
                    .await?;
                if let Some(old) = previous {
                    assert_ne!(old, pid);
                } else {
                    previous = Some(pid);
                    time::pause();
                    time::advance(Duration::from_secs(30)).await;
                    time::resume();
                    sleep(Duration::from_millis(500)).await;
                    panic!("stalled operation was not cancelled");
                }

                Ok(())
            },
        )
        .await
    })
    .await
}
