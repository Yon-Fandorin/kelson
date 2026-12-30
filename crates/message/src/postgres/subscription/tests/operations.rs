//! Checks subscription backlogs and the effects of replay and removal.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use sqlx::{query, query_scalar, raw_sql};
use tokio::time::Instant;

use super::super::{EVENTS, SUBSCRIPTIONS, remove, replay, subscriptions};
use crate::{
    Error, JobQuery, Kind, MessageKind, Rejection, Replay, Result,
    journal::time,
    postgres::{
        access::Access,
        attached::Attached,
        lock,
        query::jobs,
        tests::support::*,
        transaction::begin,
        write::{Policy, write},
    },
    rejection,
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn subscriptions_report_only_unfinished_deliveries_as_pending() -> Result<()> {
    journal(10, async |store| {
        let mut tx = begin(&store.pool).await?;
        raw_sql(
            "INSERT INTO kelson_message.subscriptions VALUES (1, 'report', 2, 'command', false, 0);
             INSERT INTO kelson_message.deliveries
                 (grp, seq, kind, topic, version, ord, ready, state, lease_until, finished)
             SELECT 1, n, 'event', 'report', 1, n, 8000, state,
                    CASE n WHEN 1 THEN now() + interval '1 minute' WHEN 2 THEN now() END,
                    finished
             FROM (VALUES (1, 'pending', NULL), (2, 'pending', NULL), (3, 'done', 0),
                          (4, 'failed', NULL), (5, 'snoozed', NULL), (6, 'blocked', NULL),
                          (7, 'dead', 0), (8, 'expired', 0), (9, 'cancelled', 0),
                          (10, 'discarded', 0)) AS deliveries(n, state, finished)",
        )
        .execute(&mut *tx)
        .await?;

        let rows = subscriptions(&mut tx).await?;
        assert_eq!((rows[0].1, rows[0].0.pending), (MessageKind::Event, 5));
        assert_eq!(
            (rows[0].0.oldest, rows[0].0.seen),
            (Some(time(1000)), time(5000))
        );
        assert_eq!(
            (rows[1].1, rows[1].0.pending, rows[1].0.oldest),
            (MessageKind::Command, 0, None)
        );

        indexes(&mut tx, SUBSCRIPTIONS, &["unfinished"]).await
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn replay_and_removal_batch_distinct_keys() -> Result<()> {
    journal(3000, async |store| {
        raw_sql(
            "UPDATE kelson_message.messages SET key = seq::text::bytea;
                 INSERT INTO kelson_message.deliveries
                    (grp, seq, kind, topic, version, key, ord, ready, state, finished)
                 SELECT 1, seq, kind, topic, version, key, appended, 0, 'done', 0
                 FROM kelson_message.messages;
                 ANALYZE kelson_message.messages; ANALYZE kelson_message.deliveries",
        )
        .execute(&store.pool)
        .await?;

        let mut tx = begin(&store.pool).await?;
        let db = &mut *tx;
        let all = Replay::new(1..=3000);
        assert_eq!(replay(db, &route(), &all).await?, 0);

        let free: i64 = query_scalar(
            "SELECT count(*) FROM (SELECT FROM kelson_message.messages
                                     FOR UPDATE SKIP LOCKED) available",
        )
        .fetch_one(&store.pool)
        .await?;
        assert_eq!(free, 3000);

        assert_eq!(replay(db, &route(), &all.include_finished()).await?, 3000);
        check_head_count(db, 3000).await?;
        assert_eq!(remove(db, &route(), None).await?, 3000);

        let promotions: i64 = query_scalar(
            "SELECT sum(generic_plans + custom_plans)::bigint FROM pg_prepared_statements
             WHERE statement LIKE 'UPDATE kelson_message.deliveries%SET head = true%'
               AND statement NOT LIKE '%pinned%'",
        )
        .fetch_one(db)
        .await?;
        assert_eq!(promotions, 1);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn bulk_operations_get_one_longer_attempt_on_the_app_pool() -> Result<()> {
    journal(1, async |store| {
        let attached = Arc::new(Attached::new(store.clone()));
        let access = || Access::new(&attached, Instant::now() - Duration::from_secs(6));
        assert_eq!(access().replay(&route(), Replay::new(1..=1)).await?, 1);

        let mut held = begin(&store.pool).await?;
        assert_eq!(replay(&mut held, &route(), &Replay::new(1..=1)).await?, 0);
        let late = Access::new(&attached, Instant::now() - Duration::from_millis(29800));
        assert_eq!(
            late.remove(&route(), None).await.unwrap_err().kind(),
            Kind::Unavailable
        );

        held.commit().await?;
        assert_eq!(heads(&store).await?, [1]);

        for (deadlock, code) in [(true, "40P01"), (false, "40001")] {
            let result = write(
                || &store.pool,
                Policy::Admin(Instant::now()),
                &AtomicBool::new(false),
                async move |db, tried| {
                    assert!(!tried.swap(true, Ordering::Relaxed));
                    assert_eq!(
                        query_scalar::<_, String>("SHOW lock_timeout")
                            .fetch_one(&mut *db)
                            .await?,
                        "5s"
                    );
                    let sql = if deadlock {
                        "DO $$ BEGIN RAISE deadlock_detected; END $$"
                    } else {
                        "DO $$ BEGIN RAISE serialization_failure; END $$"
                    };

                    query(sql).execute(db).await?;

                    Ok(())
                },
            )
            .await;

            let error = result.unwrap_err();
            assert_eq!(error.kind(), Kind::Unavailable);
            assert!(error.to_string().contains(code));
            assert!(error.to_string().contains("retry"));
        }

        assert_eq!(access().remove(&route(), None).await?, 1);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn removal_ignores_other_kinds_on_the_same_route() -> Result<()> {
    journal(1, async |store| {
        raw_sql(
            "UPDATE kelson_message.messages SET kind = 'command';
                 INSERT INTO kelson_message.deliveries
                    (grp, seq, kind, topic, version, key, ord, ready, head, lease_until)
                 VALUES (1,1,'command','report',1,'k',1,0,true,now() + interval '1 minute')",
        )
        .execute(&store.pool)
        .await?;
        let mut tx = begin(&store.pool).await?;
        assert_eq!(remove(&mut tx, &route(), None).await?, 0);
        let mut other = begin(&store.pool).await?;
        assert!(lock::try_lock(&mut other, b"k").await?);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn replay_obeys_order_and_removal_is_atomic_across_the_route() -> Result<()> {
    journal(5, async |store| {
        let mut tx = begin(&store.pool).await?;
        let db = &mut *tx;
        raw_sql(
            "UPDATE kelson_message.messages SET topic = 'other' WHERE seq = 4;
             UPDATE kelson_message.messages SET version = 2 WHERE seq = 5",
        ).execute(&mut *db).await?;

        let sub = route();
        let all = Replay::new(1..=u64::MAX);
        assert_eq!(replay(db, &sub, &Replay::new(2..=2)).await?, 1);
        query("UPDATE kelson_message.deliveries SET run = 7, pinned = true, lease_until = now() + interval '1 minute'")
            .execute(&mut *db).await?;

        assert_eq!(replay(db, &sub, &all).await?, 2);
        let head: i64 = query_scalar("SELECT seq FROM kelson_message.deliveries WHERE key IS NOT NULL AND head")
            .fetch_one(&mut *db).await?;
        assert_eq!(head, 2);

        assert_eq!(remove(db, &sub, Some(MessageKind::Event)).await.unwrap_err().kind(), Kind::FailedPrecondition);
        assert_eq!(rejection(&remove(db, &sub, None).await.unwrap_err()), Some(Rejection::Running));
        assert_eq!(subscriptions(db).await?[0].0.pending, 3);

        raw_sql(
            "UPDATE kelson_message.deliveries SET lease_until = NULL, state = 'blocked' WHERE seq = 2;
             UPDATE kelson_message.deliveries SET finished = 0, state = 'done', head = false,
                    run = 5, attempt = 2 WHERE seq = 3;
             INSERT INTO kelson_message.deliveries(grp, seq, kind, topic, version, key, ord, ready)
                 VALUES (1, 4, 'event', 'other', 1, 'k', 4000, 0)",
        ).execute(&mut *db).await?;
        query("INSERT INTO kelson_message.failures VALUES (1, 3, 1, 0, NULL, $1)")
            .bind(serde_json::to_string(&Error::from_kind(Kind::Internal).to_record())?)
            .execute(&mut *db).await?;

        assert_eq!(remove(db, &sub, None).await?, 2);
        assert!(subscriptions(db).await?.is_empty());
        assert_eq!(replay(db, &sub, &all).await.unwrap_err().kind(), Kind::NotFound);
        assert_eq!(jobs(db, &JobQuery::new("mail")).await?.len(), 2);

        tx.commit().await?;
        assert_eq!(heads(&store).await?, [4]);

        let mut tx = begin(&store.pool).await?;
        query("INSERT INTO kelson_message.subscriptions VALUES (1, 'report', 1, 'event', true, 0)")
            .execute(&mut *tx).await?;

        assert_eq!(replay(&mut tx, &sub, &all).await?, 2);
        assert_eq!(replay(&mut tx, &sub, &all).await?, 0);
        assert_eq!(replay(&mut tx, &sub, &all.include_finished()).await?, 1);

        let list = jobs(&mut tx, &JobQuery::new("mail")).await?;
        assert_eq!(list[2].attempt, 1);
        assert!(list[2].last_error.is_none());

        let runs: Vec<i64> = query_scalar("SELECT run FROM kelson_message.deliveries ORDER BY seq")
            .fetch_all(&mut *tx).await?;
        assert_eq!(runs, [0, 7, 5, 0]);

        indexes(&mut tx, EVENTS, &["replay_events"]).await?;
        tx.commit().await?;
        assert_eq!(heads(&store).await?, [1, 3]);

        let mut tx = begin(&store.pool).await?;
        assert_eq!(remove(&mut tx, &sub, None).await?, 3);
        query("INSERT INTO kelson_message.subscriptions VALUES (1, 'report', 1, 'event', false, 0)")
            .execute(&mut *tx).await?;
        assert_eq!(replay(&mut tx, &sub, &Replay::new(1..=3)).await?, 3);
        tx.commit().await?;
        assert_eq!(heads(&store).await?, [1, 2, 3, 4]);

        Ok(())
    }).await
}
