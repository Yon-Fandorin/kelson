use std::{
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use sqlx::{query, query_as, query_scalar, raw_sql};
use tokio::time::timeout;
use uuid::Uuid;

use super::support::{command, done, journal, slots};
use crate::{
    CancelDecision, Dispatcher, Error, Message, PgStore, Result, Status,
    dispatch::Dispatch,
    journal::Backend,
    postgres::{
        confirmation::committed,
        finish, lock,
        tests::{
            fixture,
            support::{inject, waiting},
        },
        transaction::begin,
        work::Work,
    },
    store::{Commit, Outcome, Store, tests::dead_warnings},
    tests::{APP, Build, Ignore, SECOND},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn crc_refill_retry_snooze_and_block() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a"), command(2, "a"), command(3, "a")])
            .await?;
        let (_guard, warnings) = dead_warnings();
        query("UPDATE kelson_message.messages SET body='broken' WHERE seq=1")
            .execute(&w.store.pool)
            .await?;

        let mut tx = begin(&w.store.pool).await?;
        lock::lock(&mut tx, [b"a".as_slice()]).await?;
        assert!(w.claim(slots(1), 1).await?.claimed.is_empty());
        assert_eq!(
            w.next_ready(slots(1)).await?.unwrap().wall,
            UNIX_EPOCH + Duration::from_millis(100)
        );

        tx.rollback().await?;

        let lease = w.take(2).await?.lease;
        assert_eq!(w.status(1).await?, Some(Status::Dead));
        assert_eq!(warnings(), 1);

        let error = Arc::new(Error::msg("retry").to_record());
        let retry = Outcome::Retry {
            delay: SECOND,
            error: error.clone(),
        };

        assert_eq!(w.settle(lease, retry).await?, Status::Failed);
        assert_eq!(
            w.next_ready(slots(1)).await?.unwrap().wall,
            UNIX_EPOCH + SECOND
        );

        assert!(w.claim(slots(1), 1).await?.claimed.is_empty());
        w.advance(1);
        let job = w.take(2).await?;
        assert_eq!(job.message.meta.attempt, 2);
        assert_eq!(
            w.settle(job.lease, Outcome::Snoozed(SECOND)).await?,
            Status::Snoozed
        );

        w.advance(1);
        let job = w.take(2).await?;
        assert_eq!(job.message.meta.attempt, 2);
        assert_eq!(
            w.settle(job.lease, Outcome::Dead { error }).await?,
            Status::Dead
        );

        assert_eq!(
            w.cancel(Uuid::from_u128(2)).await?,
            Some(CancelDecision::TooLate)
        );

        assert!(w.claim(slots(2), 2).await?.claimed.is_empty());
        assert!(w.next_ready(slots(1)).await?.is_none());

        let failures: Vec<(i64, Option<i64>)> = query_as(
            "SELECT attempt,retry FROM kelson_message.failures WHERE seq=2 ORDER BY attempt",
        )
        .fetch_all(&w.store.pool)
        .await?;

        assert_eq!(failures, [(1, Some(1_000_000_000)), (2, None)]);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_retried_claim_warns_once_for_each_unreadable_delivery() -> Result<()> {
    journal(async |w| {
        let mut expired = command(1, "expired");
        expired.expires_at = Some(UNIX_EPOCH + SECOND);
        w.put(vec![expired, command(2, "ready")]).await?;
        w.advance(1);

        // The sequence survives rollback, so only the first commit fails.
        raw_sql(
            "UPDATE kelson_message.messages SET body='broken';
             CREATE SEQUENCE fixture.attempt;
             CREATE FUNCTION fixture.retry() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
                 IF nextval('fixture.attempt') = 1 THEN RAISE deadlock_detected; END IF;
                 RETURN NEW;
             END $$;
             CREATE CONSTRAINT TRIGGER retry AFTER INSERT ON kelson_message.failures
             DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION fixture.retry()",
        )
        .execute(&w.store.pool)
        .await?;

        let (_guard, warnings) = dead_warnings();
        let batch = w.claim(slots(1), 1).await?;
        assert!(batch.claimed.is_empty() && batch.expired.is_empty());
        assert_eq!(w.status(1).await?, Some(Status::Dead));
        assert_eq!(w.status(2).await?, Some(Status::Dead));
        assert_eq!(warnings(), 2);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn rollback_outputs_on_loss_expiry_or_rejection() -> Result<()> {
    journal(async |w| {
        let mut deadline = command(2, "b");
        deadline.expires_at = Some(UNIX_EPOCH + SECOND);
        w.put(vec![command(1, "a"), deadline, command(3, "c")])
            .await?;

        // Move the database clock between append and the conditional completion.
        raw_sql(
            "CREATE FUNCTION fixture.jump() RETURNS trigger LANGUAGE plpgsql AS $$
                   BEGIN PERFORM set_config('fixture.seconds','60',true); RETURN NEW; END $$;
                 CREATE TRIGGER jump AFTER INSERT ON kelson_message.messages
                 FOR EACH ROW EXECUTE FUNCTION fixture.jump()",
        )
        .execute(&w.store.pool)
        .await?;

        let mut late = done(w.take(1).await?.lease);
        late.outcome = Outcome::Succeeded(vec![command(4, "d")]);
        assert!(matches!(w.finish(vec![late]).await?[..], [Commit::Lost]));
        assert_eq!(w.status(4).await?, None);

        raw_sql(
            "CREATE OR REPLACE FUNCTION fixture.jump() RETURNS trigger LANGUAGE plpgsql AS $$
                   BEGIN PERFORM set_config('fixture.seconds','1',true); RETURN NEW; END $$",
        )
        .execute(&w.store.pool)
        .await?;

        let job = w.take(2).await?;
        assert_eq!(
            w.settle(job.lease, Outcome::Succeeded(vec![command(5, "d")]))
                .await?,
            Status::Expired
        );
        assert_eq!(w.status(5).await?, None);

        let mut unknown = command(7, "x");
        unknown.meta.topic = "missing";
        let mut rejected = done(w.take(3).await?.lease);
        rejected.outcome = Outcome::Succeeded(vec![command(6, "d"), unknown]);

        assert!(matches!(
            w.finish(vec![rejected]).await?[..],
            [Commit::Stored {
                status: Status::Dead,
                blocks_key: false,
                replacement: Some(_),
                ..
            }]
        ));

        assert_eq!(w.status(6).await?, None);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn lost_completion_reply() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a")]).await?;
        let mut result = done(w.take(1).await?.lease);
        result.outcome = Outcome::Succeeded(vec![command(2, "a")]);

        let mut tx = begin(w.store.worker()).await?;
        inject(&mut tx, w.shared.clock.get().unwrap()).await?;
        let reply = finish::settle(&mut tx, &result).await?;
        let (pid, xid): (i32, String) =
            query_as("SELECT pg_backend_pid(),pg_current_xact_id()::text")
                .fetch_one(&mut *tx)
                .await?;

        raw_sql("COMMIT").execute(&mut *tx).await?;
        assert!(
            query_scalar::<_, bool>("SELECT pg_terminate_backend($1,2000)")
                .bind(pid)
                .fetch_one(&w.store.pool)
                .await?
        );

        assert!(tx.commit().await.is_err());
        assert!(committed(|| w.store.worker(), &xid, None).await?);

        assert!(matches!(
            reply,
            Commit::Stored {
                status: Status::Succeeded,
                ..
            }
        ));

        assert_eq!(w.status(1).await?, Some(Status::Succeeded));
        assert!(matches!(w.finish(vec![result]).await?[..], [Commit::Lost]));

        w.take(2).await?;
        assert!(w.claim(slots(2), 2).await?.claimed.is_empty());

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn cancellation_and_deadlines() -> Result<()> {
    journal(async |w| {
        let id = Uuid::from_u128;
        let mut a = command(1, "a");
        let mut b = command(2, "b");
        a.expires_at = Some(UNIX_EPOCH + SECOND);
        b.expires_at = a.expires_at;
        w.put(vec![a, b, command(3, "a"), command(4, "a")]).await?;

        assert_eq!(w.cancel(id(5)).await?, None);
        assert_eq!(w.cancel(id(3)).await?, Some(CancelDecision::Cancelled));
        assert_eq!(w.cancel(id(3)).await?, Some(CancelDecision::Cancelled));

        let lease = w.take(1).await?.lease;
        w.advance(1);
        assert_eq!(w.cancel(id(2)).await?, Some(CancelDecision::TooLate));
        assert_eq!(w.status(2).await?, Some(Status::Expired));
        assert_eq!(w.cancel(id(1)).await?, Some(CancelDecision::Requested));
        assert!(w.claim(slots(2), 2).await?.claimed.is_empty());
        assert_eq!(w.settle(lease, Outcome::Expired).await?, Status::Cancelled);

        let lease = w.take(4).await?.lease;
        assert_eq!(w.cancel(id(4)).await?, Some(CancelDecision::Requested));
        w.advance(60);
        assert!(w.claim(slots(2), 2).await?.claimed.is_empty());
        assert_eq!(w.status(4).await?, Some(Status::Cancelled));
        assert!(matches!(
            w.finish(vec![done(lease)]).await?[..],
            [Commit::Lost]
        ));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn retry_limit_and_rejected_outputs() -> Result<()> {
    journal(async |w| {
        let mut free = command(1, "a");
        free.meta.key = None;
        w.put(vec![free, command(2, "b"), command(3, "c")]).await?;
        query("UPDATE kelson_message.deliveries SET attempt=4294967295 WHERE seq=1")
            .execute(&w.store.pool)
            .await?;

        let retry = Outcome::Retry {
            delay: Duration::MAX,
            error: Error::msg("retry").to_record().into(),
        };

        let mut first = done(w.take(1).await?.lease);
        first.block_key = true;
        first.outcome = retry.clone();
        let mut duplicate = done(w.take(2).await?.lease);
        duplicate.outcome = Outcome::Succeeded(vec![command(4, "d"), command(3, "c")]);
        let mut last = done(w.take(3).await?.lease);
        last.outcome = retry;

        let commits = w.finish(vec![first, duplicate, last]).await?;
        assert!(matches!(
            &commits[..],
            [
                Commit::Stored {
                    status: Status::Dead,
                    blocks_key: false,
                    ..
                },
                Commit::Stored {
                    status: Status::Dead,
                    replacement: Some(_),
                    ..
                },
                Commit::Stored {
                    status: Status::Failed,
                    ..
                }
            ]
        ));

        assert_eq!(w.status(4).await?, None);
        assert_eq!(
            w.next_ready(slots(1)).await?.unwrap().wall,
            UNIX_EPOCH + Duration::from_nanos(i64::MAX as u64)
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn handler_settlement_verifies_the_transaction_and_forgets_the_lease() -> Result<()> {
    fixture::installed(async |pool| {
        let mut app = Dispatcher::new("jobs");
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Build>(Ignore)?;
        let job = Build { id: 1 };
        let key = job.key().unwrap();
        let id = app.send(job).await?;
        let Some(Backend::Postgres(w)) = &Dispatch::of(&app).journal else {
            unreachable!()
        };

        let result = done(w.take(id.as_u128()).await?.lease);

        for sql in [
            "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
            "UPDATE kelson_message.journal SET id=gen_random_uuid()",
        ] {
            let mut work = Work::begin(w, id, APP).await?;
            query(sql).execute(work.connection()).await?;
            let error = work.finish(&result).await.unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("READ COMMITTED on the same journal")
            );
            assert!(w.shared.held().contains_key(&result.lease));
        }

        let mut lock = pool.begin().await?;
        lock::lock(&mut lock, [key.as_bytes()]).await?;
        let mut work = Work::begin(w, id, APP).await?;
        query("SET LOCAL lock_timeout='100ms'")
            .execute(work.connection())
            .await?;
        let settle = work.finish(&result);
        tokio::pin!(settle);
        tokio::select! {
            result = &mut settle => panic!("early settlement: {result:?}"),
            wait = timeout(SECOND, waiting(&mut lock, lock::KEY)) => wait??,
        }

        assert!(
            timeout(Duration::from_millis(200), &mut settle)
                .await
                .is_err()
        );
        lock.rollback().await?;
        assert!(matches!(
            settle.await?,
            Commit::Stored {
                status: Status::Succeeded,
                ..
            }
        ));
        assert!(w.shared.held().is_empty());

        Ok(())
    })
    .await
}
