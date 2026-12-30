use std::time::Duration;

use sqlx::query_scalar;
use tokio::time::{self, timeout};

use super::*;
use crate::{
    postgres::{
        lock,
        registration::register,
        tests::{fixture, support::*},
    },
    store::tests::registrations,
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn caller_rollback_savepoints_and_isolation() -> Result<()> {
    database(async |store| {
        register(&store, Instant::now(), &registrations()).await?;
        let app = Attached::new(store.clone());
        let command = || vec![message(1, 0, None)];

        let mut tx = store.pool.begin().await?;
        query("SET LOCAL search_path = public, pg_catalog")
            .execute(&mut *tx)
            .await?;
        let batch = vec![message(2, 0, None), message(2, 0, None)];
        let err = write_in(&app, Instant::now(), &mut tx, batch)
            .await
            .unwrap_err();
        assert_eq!(err.kind(), Kind::AlreadyExists);

        write_in(&app, Instant::now(), &mut tx, command()).await?;
        let settings: (String, String) =
            query_as("SELECT current_setting('search_path'), current_setting('lock_timeout')")
                .fetch_one(&mut *tx)
                .await?;
        assert_eq!(settings, ("public, pg_catalog".into(), "0".into()));

        let counts = "SELECT (SELECT count(*) FROM kelson_message.messages),
                             (SELECT count(*) FROM kelson_message.deliveries)";
        assert_eq!(
            query_as::<_, (i64, i64)>(counts)
                .fetch_one(&mut *tx)
                .await?,
            (1, 1)
        );

        tx.rollback().await?;
        assert_eq!(
            query_as::<_, (i64, i64)>(counts)
                .fetch_one(&store.pool)
                .await?,
            (0, 0)
        );

        let mut tx = store
            .pool
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ")
            .await?;
        let err = write_in(&app, Instant::now(), &mut tx, command())
            .await
            .unwrap_err();
        assert_eq!(err.kind(), Kind::FailedPrecondition);
        tx.rollback().await?;

        let mut tx = store.pool.begin().await?;
        query("UPDATE kelson_message.journal SET id = gen_random_uuid()")
            .execute(&mut *tx)
            .await?;
        let err = write_in(&app, Instant::now(), &mut tx, command())
            .await
            .unwrap_err();
        assert_eq!(err.kind(), Kind::FailedPrecondition);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn lock_wait_uses_the_shorter_budget_and_releases_the_connection() -> Result<()> {
    database(async |store| {
        let mut holder = store.pool.begin().await?;
        lock::lock(&mut holder, [b"held".as_slice()]).await?;
        let single = fixture::single(&store.pool);

        let app = Attached::new(store);
        let event = || vec![message(1, 1, Some("held"))];
        let short = || Instant::now() - LOCK_WAIT + Duration::from_millis(300);
        let bound = Duration::from_secs(2);

        let mut tx = single.begin().await?;
        for (wait, started) in [("0", short()), ("50ms", Instant::now())] {
            query("SELECT set_config('lock_timeout', $1, true)")
                .bind(wait)
                .execute(&mut *tx)
                .await?;
            let error = timeout(bound, write_in(&app, started, &mut tx, event()))
                .await?
                .unwrap_err();
            assert_eq!(error.kind(), Kind::Unavailable);
            assert!(error.to_string().contains("55P03"));
            let restored: String = query_scalar("SHOW lock_timeout")
                .fetch_one(&mut *tx)
                .await?;
            assert_eq!(restored, wait);
        }

        tx.rollback().await?;

        for reuse in [true, false] {
            let mut tx = single.begin().await?;
            query("SET LOCAL lock_timeout = '1min'")
                .execute(&mut *tx)
                .await?;
            tokio::select! {
                result = write_in(&app, short(), &mut tx, event()) => {
                    panic!("expected a lock wait: {result:?}")
                },
                ready = waiting(&mut holder, lock::KEY) => ready?,
            }

            timeout(bound, async {
                if reuse {
                    // The first query after cancellation can receive the outstanding error.
                    if let Err(error) = query("SELECT 1").execute(&mut *tx).await {
                        assert_eq!(state(&error.into()), Some("55P03"));
                    }

                    let restored: String = query_scalar("SHOW lock_timeout")
                        .fetch_one(&mut *tx)
                        .await?;
                    assert_eq!(restored, "1min");
                    tx.rollback().await?;
                } else {
                    drop(tx);
                }

                query("SELECT 1").execute(&single).await?;

                Ok::<_, Error>(())
            })
            .await??;
        }

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn admission_deadline_does_not_drop_an_in_flight_query() -> Result<()> {
    database(async |store| {
        let mut holder = store.pool.begin().await?;
        lock::lock(&mut holder, [b"held".as_slice()]).await?;
        let mut tx = store.pool.begin().await?;
        let app = Attached::new(store);
        let event = vec![message(1, 1, Some("held"))];
        let write = write_in(&app, Instant::now(), &mut tx, event);
        tokio::pin!(write);
        tokio::select! {
            result = &mut write => panic!("expected a lock wait: {result:?}"),
            ready = waiting(&mut holder, lock::KEY) => ready?,
        }

        // Expire only the client deadline while PostgreSQL still owns the wait.
        time::pause();
        time::advance(LOCK_WAIT).await;
        time::resume();

        assert!(
            timeout(Duration::from_millis(20), &mut write)
                .await
                .is_err()
        );

        holder.rollback().await?;
        write.await
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn deadlock_requires_retrying_the_whole_transaction() -> Result<()> {
    database(async |store| {
        let app = Attached::new(store);
        let mut a = app.store.pool.begin().await?;
        let mut b = app.store.pool.begin().await?;
        for (tx, id, key) in [(&mut a, 1, "a"), (&mut b, 2, "b")] {
            query("SET LOCAL deadlock_timeout = '50ms'")
                .execute(&mut **tx)
                .await?;
            write_in(&app, Instant::now(), tx, vec![message(id, 1, Some(key))]).await?;
        }

        let cross = async |mut tx: Transaction<'static, Postgres>, id, key: &str| {
            let result = write_in(
                &app,
                Instant::now(),
                &mut tx,
                vec![message(id, 1, Some(key))],
            )
            .await;
            tx.rollback().await?;

            result
        };

        let (a, b) = tokio::join!(cross(a, 3, "b"), cross(b, 4, "a"));
        assert_ne!(a.is_ok(), b.is_ok());
        let error = a.and(b).unwrap_err();
        assert_eq!(error.kind(), Kind::Unavailable);
        assert!(
            error
                .to_string()
                .contains("roll back and retry the whole transaction")
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn statement_timeout_and_ignored_sql_errors_are_distinct() -> Result<()> {
    database(async |store| {
        let mut holder = store.pool.begin().await?;
        lock::lock(&mut holder, [b"held".as_slice()]).await?;
        let mut tx = store.pool.begin().await?;
        let app = Attached::new(store);
        let send = async |tx: &mut Transaction<'_, Postgres>| {
            write_in(&app, Instant::now(), tx, vec![message(1, 1, Some("held"))]).await
        };

        query("SET LOCAL statement_timeout = '100ms'")
            .execute(&mut *tx)
            .await?;
        let error = send(&mut tx).await.unwrap_err();
        assert_eq!(error.kind(), Kind::Unavailable);
        assert!(error.to_string().contains("57014"));

        assert!(query("SELECT 1/0").execute(&mut *tx).await.is_err());
        let error = send(&mut tx).await.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(
            error
                .to_string()
                .contains("an earlier SQL error was ignored")
        );

        tx.rollback().await?;

        Ok(())
    })
    .await
}
