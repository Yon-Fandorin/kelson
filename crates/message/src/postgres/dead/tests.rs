use sqlx::{query_as, raw_sql};
use tokio::time::Instant;

use super::*;
use crate::{
    JobQuery, Kind, Replay, Retention, Status,
    journal::time,
    postgres::{
        dead::{release_dead, retry_dead},
        query::jobs,
        retention::prune,
        store::Database,
        subscription::replay,
        tests::support::*,
        transaction::begin,
        write::{Policy, write},
    },
    rejection,
};

async fn retry(store: &Database, n: u128) -> Result<()> {
    write(
        || &store.pool,
        Policy::Admission(Instant::now(), None),
        &id(n),
        async |db, id| retry_dead(db, "mail", *id).await,
    )
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn retries_claim_the_head_or_roll_back_and_release_promotes_the_next() -> Result<()> {
    journal(4, async |store| {
        raw_sql(
            "UPDATE kelson_message.messages SET visible = 8000000000000000000 WHERE seq = 3;
             INSERT INTO kelson_message.deliveries
                 (grp, seq, kind, topic, version, key, head, ord, ready, state, finished)
             SELECT 1, seq, kind, topic, version, key, seq = 2, appended, 0,
                    CASE WHEN seq = 2 THEN 'pending' ELSE 'dead' END,
                    CASE WHEN seq <> 2 THEN 0 END FROM kelson_message.messages",
        )
        .execute(&store.pool)
        .await?;

        retry(&store, 3).await?;
        retry(&store, 4).await?;
        assert_eq!(heads(&store).await?, [3, 4]);

        assert_eq!(
            rejection(&retry(&store, 1).await.unwrap_err()),
            Some(Rejection::KeyHeld)
        );

        let mut tx = begin(&store.pool).await?;
        let list = jobs(&mut tx, &JobQuery::new("mail")).await?;
        assert_eq!((list[0].status, list[0].attempt), (Status::Dead, 1));
        assert_eq!(list[2].ready_at, time(8_000_000_000_000_000_000));
        assert_eq!(list[3].attempt, 2);

        raw_sql(
            "UPDATE kelson_message.deliveries SET state = 'blocked' WHERE seq = 4;
             INSERT INTO kelson_message.failures VALUES (1, 4, 2, 0, NULL, '{}')",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        prune(&store, Retention::default()).await?;
        retry(&store, 4).await?;
        assert_eq!(heads(&store).await?, [3, 4]);

        let mut tx = begin(&store.pool).await?;
        query("UPDATE kelson_message.deliveries SET state = 'blocked' WHERE seq = 4")
            .execute(&mut *tx)
            .await?;
        release_dead(&mut tx, "mail", id(4)).await?;

        let row: (i64, String, i64) = query_as(
            "SELECT d.attempt, state, f.attempt FROM kelson_message.deliveries d
             JOIN kelson_message.failures f USING (grp, seq) WHERE seq = 4",
        )
        .fetch_one(&mut *tx)
        .await?;
        assert_eq!(row, (3, "dead".into(), 2));

        assert_eq!(
            rejection(&release_dead(&mut tx, "mail", id(4)).await.unwrap_err()),
            Some(Rejection::NotBlocked)
        );

        tx.commit().await?;
        assert_eq!(heads(&store).await?, [2, 3]);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn retry_rejections_require_a_matching_live_route_and_attempt() -> Result<()> {
    journal(6, async |store| {
        raw_sql(
            "INSERT INTO kelson_message.deliveries
                 (grp, seq, kind, topic, version, ord, ready, state, attempt, expires, lease_until)
             SELECT 1, seq, kind, topic, version, appended, 0,
                    CASE seq WHEN 1 THEN 'pending' WHEN 2 THEN 'expired' WHEN 3 THEN 'pending'
                             ELSE 'dead' END,
                    CASE WHEN seq = 4 THEN 4294967295 ELSE 1 END,
                    CASE WHEN seq = 5 THEN 0 END,
                    CASE WHEN seq = 1 THEN now() + interval '1 minute' END
             FROM kelson_message.messages;
             UPDATE kelson_message.subscriptions SET kind = 'command'",
        )
        .execute(&store.pool)
        .await?;

        for (n, reason) in [
            (1, Rejection::Running),
            (2, Rejection::Expired),
            (3, Rejection::NotDead),
            (4, Rejection::NoAttemptLeft),
            (5, Rejection::Expired),
            (6, Rejection::NoHandler),
        ] {
            assert_eq!(
                rejection(&retry(&store, n).await.unwrap_err()),
                Some(reason)
            );
        }

        let mut tx = begin(&store.pool).await?;
        assert_eq!(
            retry_dead(&mut tx, "mail", id(7)).await.unwrap_err().kind(),
            Kind::NotFound
        );
        assert_eq!(
            release_dead(&mut tx, "other", id(6))
                .await
                .unwrap_err()
                .kind(),
            Kind::NotFound
        );
        assert_eq!(
            replay(&mut tx, &route(), &Replay::new(1..=6))
                .await
                .unwrap_err()
                .kind(),
            Kind::FailedPrecondition
        );

        query("DELETE FROM kelson_message.subscriptions")
            .execute(&mut *tx)
            .await?;
        let missing = retry_dead(&mut tx, "mail", id(6)).await.unwrap_err();
        assert_eq!(rejection(&missing), Some(Rejection::NoHandler));

        Ok(())
    })
    .await
}
