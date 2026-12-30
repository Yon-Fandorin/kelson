//! Checks which originals and delivery records survive pruning.

use std::time::Duration;

use super::fixture::*;
use crate::{
    JobQuery, MessageKind, Replay, Retention, Status,
    sqlite::{journal::Journal, retention::Sweep},
    store::{ReadyAt, Slots},
};

#[tokio::test]
async fn a_blocked_failure_survives_pruning_and_retries_in_place() {
    let f = Fixture::new().await;
    f.put(vec![command(1), command(2)]).await;
    let first = f.take(GROUP).await;
    for (status, expected) in [(Status::Running, 1), (Status::Pending, 2)] {
        let query = JobQuery::new(GROUP).status(status).limit(1);
        let jobs = f.store.call(query, Journal::jobs).await.unwrap();
        assert_eq!(jobs[0].id, id(expected));
    }

    f.complete(first.lease, dead(), true).await;
    f.advance(Duration::from_hours(31 * 24));
    assert_eq!(
        f.store
            .prune(Retention::new(Duration::MAX, Duration::MAX))
            .await
            .unwrap()
            .removed,
        0
    );

    assert_eq!(
        f.store.prune(Retention::default()).await.unwrap().removed,
        0
    );

    let query = JobQuery::new(GROUP).status(Status::Dead).limit(1);
    let jobs = f.store.call(query, Journal::jobs).await.unwrap();
    assert_eq!(jobs[0].id, id(1));
    assert!(jobs[0].blocks_key);
    assert_eq!(jobs[0].last_error.as_ref().unwrap().causes, ["failed"]);

    f.store
        .call((GROUP.to_owned(), id(1)), Journal::retry_dead)
        .await
        .unwrap();

    let again = f.take(GROUP).await;
    assert_eq!(
        (again.message.meta.id, again.message.meta.attempt),
        (id(1), 2)
    );

    f.finish(again.lease, dead()).await;
    assert_eq!(f.take(GROUP).await.lease.seq, 2);

    assert!(
        f.store
            .call((GROUP.to_owned(), id(1)), Journal::retry_dead)
            .await
            .is_err()
    );
    assert_eq!(f.status(1).await, Some(Status::Dead));
}

#[tokio::test]
async fn retention_keeps_all_receipts_until_the_last_one_expires() {
    let f = Fixture::with_route(subscription(GROUP)).await;
    register(&f.store, vec![subscription("mail")])
        .await
        .unwrap();
    f.put(vec![event(1), event(2)]).await;
    f.finish(f.take("mail").await.lease, success()).await;
    f.finish(
        f.take_slot(Slots {
            kind: MessageKind::Event,
            ..slots(GROUP)
        })
        .await
        .lease,
        dead(),
    )
    .await;

    for group in [GROUP, "mail"] {
        f.finish(
            f.take_slot(Slots {
                kind: MessageKind::Event,
                ..slots(group)
            })
            .await
            .lease,
            success(),
        )
        .await;
    }

    f.advance(Duration::from_hours(24));
    assert_eq!(
        f.store.prune(Retention::default()).await.unwrap().removed,
        1
    );

    let replay = (subscription("mail").into(), Replay::new(1..=2));
    assert_eq!(f.store.call(replay, Journal::replay).await.unwrap(), 0);

    f.advance(Duration::from_hours(29 * 24));
    assert_eq!(
        f.store.prune(Retention::default()).await.unwrap().removed,
        1
    );
    assert_eq!(
        f.db()
            .query_one("SELECT count(*) FROM deliveries", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn orphan_retention_starts_at_visibility_and_is_paged() {
    let f = Fixture::new().await;
    let messages = (1..=1001)
        .map(|n| {
            let mut m = event(n);
            m.meta.topic = "quiet";
            m.visible_at = Some(ReadyAt {
                wall: at(1),
                monotonic: None,
            });

            m
        })
        .collect();
    f.put(messages).await;

    f.advance(Duration::from_hours(24));
    let prune = || f.store.prune(Retention::default());
    assert_eq!(
        prune().await.unwrap(),
        Sweep {
            removed: 0,
            more: true
        }
    );

    f.advance(Duration::from_secs(1));
    assert_eq!(
        prune().await.unwrap(),
        Sweep {
            removed: 1,
            more: false
        }
    );
    assert_eq!(
        prune().await.unwrap(),
        Sweep {
            removed: 1000,
            more: false
        }
    );
}
