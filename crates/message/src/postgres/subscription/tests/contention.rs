//! Checks what removal and replay see after waiting for another transaction.

use std::time::Duration;

use sqlx::{PgConnection, query, query_scalar, raw_sql};
use tokio::time::{sleep, timeout};

use super::super::{remove, replay};
use crate::{
    Dispatcher, Error, MessageKind, Rejection, Replay, Result,
    dispatch::Dispatch,
    postgres::{
        claim, dead::retry_dead, error::state, store::Database, submit, tests::support::*,
        transaction::begin,
    },
    rejection,
    store::{Slots, Submit},
};

#[derive(crate::Event, serde::Serialize, serde::Deserialize)]
#[event(topic = "report")]
struct Report;

async fn publish(db: &mut PgConnection, topic: &'static str) -> Result<()> {
    let mut event =
        Dispatch::of(&Dispatcher::new("app")).encode(Report, None, Default::default())?;
    event.meta.topic = topic;
    event.meta.key = Some("k".into());
    submit::submit(
        db,
        &Submit::New {
            messages: vec![event],
            once: None,
            max_outstanding: None,
        },
    )
    .await?;

    Ok(())
}

async fn remove_after_commit(
    store: &Database,
    mut held: sqlx::Transaction<'static, sqlx::Postgres>,
) -> Result<usize> {
    let mut tx = begin(&store.pool).await?;
    let sub = route();
    let waiting = remove(&mut tx, &sub, None);
    tokio::pin!(waiting);
    let blocked = async {
        while !query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT FROM pg_locks WHERE NOT granted
                            AND pg_backend_pid() = ANY(pg_blocking_pids(pid)))",
        )
        .fetch_one(&mut *held)
        .await?
        {
            sleep(Duration::from_millis(2)).await;
        }

        Ok::<_, Error>(())
    };

    tokio::select! {
        result = &mut waiting => panic!("removal did not wait: {result:?}"),
        result = timeout(Duration::from_secs(2), blocked) => result??,
    }

    held.commit().await?;

    waiting.await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn removal_rechecks_a_claim_after_it_commits() -> Result<()> {
    journal(0, async |store| {
        let mut tx = begin(&store.pool).await?;
        publish(&mut tx, "report").await?;
        tx.commit().await?;

        let mut held = begin(store.worker()).await?;
        let slot = Slots {
            route: 0,
            kind: MessageKind::Event,
            group: "mail".into(),
            topic: "report",
            version: 1,
            available: 1,
        };

        let (claimed, _) = claim::take(&mut held, &[slot], 1).await?;
        assert_eq!(claimed.len(), 1);
        let error = remove_after_commit(&store, held).await.unwrap_err();
        assert_eq!(rejection(&error), Some(Rejection::Running));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn removal_includes_a_retry_after_it_commits() -> Result<()> {
    journal(1, async |store| {
        query(
            "INSERT INTO kelson_message.deliveries
                (grp, seq, kind, topic, version, key, ord, ready, state, finished)
               VALUES (1, 1, 'event', 'report', 1, 'k', 1, 0, 'dead', 0)",
        )
        .execute(&store.pool)
        .await?;
        let mut held = begin(&store.pool).await?;
        retry_dead(&mut held, "mail", id(1)).await?;
        assert_eq!(remove_after_commit(&store, held).await?, 1);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn only_changes_to_a_key_wait_for_a_publication_on_another_topic() -> Result<()> {
    journal(2, async |store| {
        raw_sql(
            "INSERT INTO kelson_message.deliveries
                    (grp, seq, kind, topic, version, key, ord, ready, state, finished, head)
                 VALUES (1,1,'event','report',1,'k',1,0,'dead',0,false),
                        (1,2,'event','report',1,'k',2,0,'pending',NULL,true)",
        )
        .execute(&store.pool)
        .await?;
        let mut held = begin(&store.pool).await?;
        publish(&mut held, "other").await?;

        let sub = route();
        for operation in ["noop", "retry", "replay", "remove"] {
            let mut tx = begin(&store.pool).await?;
            query("SET LOCAL lock_timeout = '100ms'")
                .execute(&mut *tx)
                .await?;
            let error = match operation {
                "noop" => {
                    assert_eq!(replay(&mut tx, &sub, &Replay::new(1..=2)).await?, 0);
                    continue;
                },
                "retry" => retry_dead(&mut tx, "mail", id(1)).await.unwrap_err(),
                "replay" => replay(&mut tx, &sub, &Replay::new(1..=1).include_finished())
                    .await
                    .unwrap_err(),
                _ => remove(&mut tx, &sub, None).await.unwrap_err(),
            };

            assert_eq!(state(&error), Some("55P03"), "{operation}");
        }

        held.commit().await?;

        Ok(())
    })
    .await
}
