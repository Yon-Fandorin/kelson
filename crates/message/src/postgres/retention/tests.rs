use std::time::Duration;

use sqlx::{query_scalar, raw_sql};
use tokio::time::timeout;

use super::*;
use crate::{
    CommandId, Kind, PgStore, Replay, Subscription,
    postgres::{
        dead::retry_dead, store::Database, subscription::replay, tests::support::*, transaction::*,
    },
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_page_of_retained_originals_stays_unlocked() -> Result<()> {
    journal(3000, async |store| {
        let mut tx = begin(store.worker()).await?;
        let keep = Retention::new(Duration::MAX, Duration::MAX);
        assert_eq!(sweep(&mut tx, &keep).await?, (0, true));

        let rows: i64 = query_scalar(
            "SELECT count(*) FROM (SELECT FROM kelson_message.messages WHERE seq <= 1000
                                   FOR UPDATE SKIP LOCKED) available",
        )
        .fetch_one(&store.pool)
        .await?;
        assert_eq!(rows, 1000);

        tx.commit().await?;

        prune(&store, keep).await?;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn only_one_server_sweeps_a_page_and_the_next_resumes_then_wraps() -> Result<()> {
    journal(2001, async |store| {
        let other = Database::from(PgStore::open(store.pool.clone()).await?);
        query("UPDATE kelson_message.messages SET visible = 8000000000000000000")
            .execute(&store.pool)
            .await?;

        let retention = Retention::default();
        let mut tx = begin(store.worker()).await?;
        query("SELECT swept FROM kelson_message.journal FOR UPDATE")
            .execute(&mut *tx)
            .await?;
        timeout(Duration::from_secs(2), prune(&other, retention)).await??;
        assert_eq!(sweep(&mut tx, &retention).await?, (0, true));

        let cursor = "SELECT swept, (SELECT count(*) FROM kelson_message.messages)
                      FROM kelson_message.journal";
        assert_eq!(
            query_as::<_, (i64, i64)>(cursor)
                .fetch_one(&mut *tx)
                .await?,
            (1000, 2001)
        );

        indexes(&mut tx, PAGE, &["messages_pkey", "recipients"]).await?;
        indexes(&mut tx, DELETE, &["recipients"]).await?;

        tx.commit().await?;

        query("UPDATE kelson_message.messages SET visible = 0")
            .execute(&store.pool)
            .await?;
        store.pool.close().await;
        prune(&other, retention).await?;
        assert_eq!(
            query_as::<_, (i64, i64)>(cursor)
                .fetch_one(other.worker())
                .await?,
            (0, 1000)
        );

        let mut tx = begin(store.worker()).await?;
        assert_eq!(sweep(&mut tx, &retention).await?, (1000, false));
        tx.commit().await?;

        assert_eq!(
            query_as::<_, (i64, i64)>(cursor)
                .fetch_one(store.worker())
                .await?,
            (0, 0)
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn all_receipts_survive_until_the_last_retention_period_ends() -> Result<()> {
    journal(7, async |store| {
        raw_sql(
            "UPDATE kelson_message.messages SET visible = 8000000000000000000 WHERE seq = 5;
             INSERT INTO kelson_message.deliveries
                 (grp, seq, kind, topic, version, ord, ready, state, finished)
             SELECT grp, seq, 'event', 'report', 1, 0, 0, state,
                    CASE WHEN state IN ('blocked', 'pending') THEN NULL
                         WHEN state = 'discarded' THEN 8000000000000000000
                         ELSE (extract(epoch FROM now() - interval '2 days') * 1e9)::bigint END
             FROM (VALUES (1,1,'dead'), (2,1,'done'), (1,2,'done'), (2,2,'done'),
                          (1,3,'done'), (2,3,'pending'), (1,4,'blocked'),
                          (1,5,'discarded'), (1,6,'discarded')) t(grp,seq,state);
             INSERT INTO kelson_message.failures VALUES (1, 1, 1, 0, NULL, '{}');
             INSERT INTO kelson_message.submissions VALUES (1, 'once', 'key', NULL)",
        )
        .execute(&store.pool)
        .await?;

        let remaining = "SELECT seq FROM kelson_message.messages ORDER BY seq";
        prune(&store, Retention::new(Duration::MAX, Duration::MAX)).await?;
        assert_eq!(
            query_scalar::<_, i64>(remaining)
                .fetch_all(&store.pool)
                .await?
                .len(),
            7
        );

        prune(&store, Retention::default()).await?;
        assert_eq!(
            query_scalar::<_, i64>(remaining)
                .fetch_all(&store.pool)
                .await?,
            [1, 3, 4, 5]
        );

        let receipts = "SELECT (SELECT count(*) FROM kelson_message.deliveries WHERE seq = 1),
                               (SELECT count(*) FROM kelson_message.failures),
                               (SELECT count(*) FROM kelson_message.submissions)";
        assert_eq!(
            query_as::<_, (i64, i64, i64)>(receipts)
                .fetch_one(&store.pool)
                .await?,
            (2, 1, 1)
        );

        prune(&store, Retention::new(Duration::ZERO, Duration::ZERO)).await?;
        assert_eq!(
            query_scalar::<_, i64>(remaining)
                .fetch_all(&store.pool)
                .await?,
            [3, 4, 5]
        );
        assert_eq!(
            query_as::<_, (i64, i64, i64)>(receipts)
                .fetch_one(&store.pool)
                .await?,
            (0, 0, 0)
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn requeue_and_pruning_serialize_on_the_original() -> Result<()> {
    journal(3, async |store| {
        raw_sql(
            "INSERT INTO kelson_message.deliveries
                 (grp, seq, kind, topic, version, key, ord, ready, state, finished)
             VALUES (1, 1, 'event', 'report', 1, 'k', 1, 0, 'discarded', 0),
                    (1, 2, 'event', 'report', 1, 'k', 2, 0, 'dead', 0)",
        )
        .execute(&store.pool)
        .await?;

        let mut tx = begin(&store.pool).await?;
        let sub = Subscription::new("mail", "report", 1);
        let range = Replay::new(1..=1);
        let id = CommandId::from_u128(2);
        assert_eq!(replay(&mut tx, &sub, &range).await?, 1);

        // A foreign key check alone can take a key-share lock after updating the delivery.
        // Block the explicit original lock without interfering with that check.
        let mut gate = begin(store.worker()).await?;
        query("SELECT seq FROM kelson_message.messages WHERE seq = 2 FOR NO KEY UPDATE")
            .execute(&mut *gate)
            .await?;

        {
            let retry = retry_dead(&mut tx, "mail", id);
            tokio::pin!(retry);
            assert!(
                timeout(Duration::from_millis(100), &mut retry)
                    .await
                    .is_err()
            );
            let unlocked: Option<i64> = query_scalar(
                "SELECT seq FROM kelson_message.deliveries WHERE seq = 2 FOR UPDATE SKIP LOCKED",
            )
            .fetch_optional(&mut *gate)
            .await?;
            assert_eq!(unlocked, Some(2));
            gate.commit().await?;
            retry.await?;
        }

        let available: Vec<i64> = timeout(
            Duration::from_secs(2),
            query_scalar("SELECT seq FROM kelson_message.messages FOR UPDATE SKIP LOCKED")
                .fetch_all(store.worker()),
        )
        .await??;
        assert_eq!(available, [3]);

        let retention = Retention::default();
        timeout(Duration::from_secs(2), prune(&store, retention)).await??;
        tx.commit().await?;
        prune(&store, retention).await?;
        let left: Vec<i64> = query_scalar("SELECT seq FROM kelson_message.messages ORDER BY seq")
            .fetch_all(&store.pool)
            .await?;
        assert_eq!(left, [1, 2]);

        // If pruning wins, the waiting operation must not recreate a delivery.
        query("UPDATE kelson_message.deliveries SET head = false, state = 'dead', finished = 0")
            .execute(&store.pool)
            .await?;

        let mut sweep_tx = begin(store.worker()).await?;
        assert_eq!(sweep(&mut sweep_tx, &retention).await?, (2, false));

        let mut app = begin(&store.pool).await?;
        let request = range.include_finished();
        let waiting = replay(&mut app, &sub, &request);
        tokio::pin!(waiting);
        assert!(
            timeout(Duration::from_millis(100), &mut waiting)
                .await
                .is_err()
        );

        sweep_tx.commit().await?;
        assert_eq!(waiting.await?, 0);
        let mut tx = begin(&store.pool).await?;
        assert_eq!(
            retry_dead(&mut tx, "mail", id).await.unwrap_err().kind(),
            Kind::NotFound
        );

        Ok(())
    })
    .await
}
