use sqlx::{postgres::PgPoolOptions, query_as};
use tokio::time::timeout;

use super::*;
use crate::{
    Error, Kind, MessageKind,
    postgres::{tests::support::*, transaction::*},
    store::{LOCK_WAIT, Submit, tests::registrations},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn publication_sees_registration_and_policy_changes_after_waiting() -> Result<()> {
    database(async |store| {
        let mut routes = registrations();
        let event = |id| Submit::FollowUp(vec![message(id, 1, Some("room"))]);
        send(&store, &event(1)).await?;

        for id in [2, 3] {
            let mut tx = begin(&store.pool).await?;
            install(&mut tx, &routes[1..]).await?;
            race(tx, send(&store, &event(id)), lock::TOPIC).await?;
            routes[1].ordering = Ordering::Key;
        }

        let counts: Vec<(i64, i64, i64)> = query_as(
            "SELECT count(d.seq), count(d.key), count(*) FILTER (WHERE head)
             FROM kelson_message.messages LEFT JOIN kelson_message.deliveries d USING(seq)
             GROUP BY seq ORDER BY seq",
        )
        .fetch_all(&store.pool)
        .await?;
        assert_eq!(counts, [(0, 0, 0), (2, 1, 2), (2, 2, 1)]);

        routes[1].kind = MessageKind::Command;
        let err = register(&store, Instant::now(), &routes[1..])
            .await
            .unwrap_err();
        assert_eq!(err.kind(), Kind::FailedPrecondition);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn unchanged_registration_does_not_block_publication() -> Result<()> {
    database(async |store| {
        register(&store, Instant::now(), &registrations()[1..]).await?;
        query("UPDATE kelson_message.subscriptions SET seen = 0")
            .execute(&store.pool)
            .await?;
        let mut tx = store.pool.begin().await?;
        append(&mut tx, &[message(1, 1, None)]).await?;

        let worker = store.clone();
        tokio::spawn(async move {
            // Add an unrelated command on the first restart, then refresh all routes.
            for _ in 0..2 {
                register(&worker, Instant::now(), &registrations()).await?;
            }

            send(&worker, &Submit::FollowUp(vec![message(2, 1, None)])).await
        })
        .await??;

        assert!(
            query_scalar::<_, bool>("SELECT bool_and(seen > 0) FROM kelson_message.subscriptions")
                .fetch_one(&store.pool)
                .await?
        );

        tx.rollback().await?;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn registering_a_new_route_waits_for_an_existing_subscription() -> Result<()> {
    database(async |store| {
        let routes = registrations();
        register(&store, Instant::now(), &routes[..1]).await?;
        let mut tx = begin(&store.pool).await?;
        query("SELECT FROM kelson_message.subscriptions FOR UPDATE")
            .execute(&mut *tx)
            .await?;

        let release = async {
            sleep(Duration::from_millis(400)).await;
            tx.commit().await?;

            Ok::<_, Error>(())
        };

        tokio::try_join!(register(&store, Instant::now(), &routes), release)?;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_waiting_registration_yields_to_publishers_and_restarts() -> Result<()> {
    database(async |store| {
        let routes = registrations();
        let old = &routes[1..2];
        register(&store, Instant::now(), old).await?;
        let mut holder = begin(&store.pool).await?;
        append(&mut holder, &[message(1, 1, None)]).await?;

        let register_more = register(&store, Instant::now(), &routes[1..]);
        let publish = async {
            waiting(&mut holder, lock::TOPIC).await?;
            // An unchanged server can still refresh the old route immediately.
            query("SELECT FROM kelson_message.subscriptions FOR UPDATE NOWAIT")
                .execute(&store.pool)
                .await?;
            register(&store, Instant::now(), old).await?;
            let event = Submit::FollowUp(vec![message(2, 1, None)]);
            send(&store, &event).await?;
            waiting(&mut holder, lock::TOPIC).await?;
            holder.commit().await?;

            Ok::<_, Error>(())
        };

        timeout(Duration::from_secs(2), async {
            tokio::try_join!(register_more, publish)
        })
        .await??;

        send(&store, &Submit::FollowUp(vec![message(3, 1, None)])).await?;
        let counts: Vec<i64> = query_scalar(
            "SELECT count(*) FROM kelson_message.deliveries GROUP BY seq ORDER BY seq",
        )
        .fetch_all(&store.pool)
        .await?;
        assert_eq!(counts, [1, 1, 2]);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn an_exclusive_waiter_precedes_the_next_publication() -> Result<()> {
    database(async |mut store| {
        store.pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_lazy_with((*store.pool.connect_options()).clone());

        let routes = registrations();
        let mut tx = begin(&store.pool).await?;
        append(&mut tx, &[message(1, 1, None)]).await?;

        let publish = async {
            waiting(&mut tx, lock::TOPIC).await?;
            tx.commit().await?;
            for id in 2..=4 {
                let mut tx = begin(&store.pool).await?;
                append(&mut tx, &[message(id, 1, None)]).await?;
                tx.commit().await?;
            }

            Ok::<_, Error>(())
        };

        timeout(Duration::from_secs(2), async {
            tokio::try_join!(register(&store, Instant::now(), &routes[1..]), publish)
        })
        .await??;

        let count: i64 = query_scalar("SELECT count(*) FROM kelson_message.deliveries")
            .fetch_one(&store.pool)
            .await?;
        assert_eq!(count, 6);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn retries_share_the_original_registration_budget() -> Result<()> {
    database(async |store| {
        let mut tx = begin(&store.pool).await?;
        append(&mut tx, &[message(1, 1, None)]).await?;
        let started = Instant::now() - LOCK_WAIT + Duration::from_millis(300);

        let error = timeout(
            Duration::from_secs(2),
            register(&store, started, &registrations()),
        )
        .await?
        .unwrap_err();
        assert_eq!(error.kind(), Kind::Unavailable);

        let count: i64 = query_scalar("SELECT count(*) FROM kelson_message.subscriptions")
            .fetch_one(&mut *tx)
            .await?;
        assert_eq!(count, 0);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn refresh_cannot_overwrite_a_concurrent_policy_change() -> Result<()> {
    database(async |store| {
        let routes = registrations();
        register(&store, Instant::now(), &routes[..1]).await?;
        let mut tx = begin(&store.pool).await?;
        append(&mut tx, &[message(1, 1, None)]).await?;

        let change = async {
            waiting(&mut tx, lock::TOPIC).await?;
            query("UPDATE kelson_message.subscriptions SET ordered = false")
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;

            Ok::<_, Error>(())
        };

        let (result, change) = tokio::join!(register(&store, Instant::now(), &routes), change);
        change?;
        let error = result.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(error.to_string().contains("restart"));

        let policies: Vec<bool> = query_scalar("SELECT ordered FROM kelson_message.subscriptions")
            .fetch_all(&store.pool)
            .await?;
        assert_eq!(policies, [false]);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn registration_rechecks_an_apparent_commit_with_no_subscription() -> Result<()> {
    database(async |store| {
        // Simulate a reused transaction ID by losing the first insert at commit.
        sqlx::raw_sql(
            "CREATE SEQUENCE attempts;
             CREATE FUNCTION lose_first() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
                 IF nextval('public.attempts') = 1 THEN
                     DELETE FROM kelson_message.subscriptions;
                 END IF;
                 RETURN NULL;
             END $$;
             CREATE CONSTRAINT TRIGGER lose_first AFTER INSERT ON kelson_message.subscriptions
             DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION lose_first()",
        )
        .execute(&store.pool)
        .await?;
        register(&store, Instant::now(), &registrations()[..1]).await?;
        send(&store, &Submit::FollowUp(vec![message(1, 0, None)])).await?;

        Ok(())
    })
    .await
}
