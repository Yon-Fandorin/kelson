//! Checks replay order and the eligibility of earlier deliveries.

use super::fixture::*;
use crate::{Replay, Subscription, sqlite::journal::Journal, store::Store};

#[tokio::test]
async fn replay_uses_the_original_order_and_never_reuses_a_run() {
    let f = Fixture::new().await;
    f.put(vec![event(1)]).await;
    register(&f.store, vec![subscription("mail")])
        .await
        .unwrap();
    f.put(vec![event(2)]).await;

    let replay = |include_finished| {
        let r = Replay::new(1..=2);

        (
            subscription("mail").into(),
            if include_finished {
                r.include_finished()
            } else {
                r
            },
        )
    };

    assert_eq!(
        f.store.call(replay(false), Journal::replay).await.unwrap(),
        1
    );

    let first = f.take("mail").await;
    assert_eq!(first.lease.seq, 1);
    f.finish(first.lease.clone(), success()).await;

    assert_eq!(
        f.store.call(replay(false), Journal::replay).await.unwrap(),
        0
    );
    assert_eq!(
        f.store.call(replay(true), Journal::replay).await.unwrap(),
        1
    );

    let again = f.take("mail").await;
    assert_eq!(again.lease.seq, 1);
    assert!(again.lease.run > first.lease.run);
}

#[tokio::test]
async fn replay_cannot_displace_a_started_head() {
    let f = Fixture::new().await;
    f.put(vec![event(1)]).await;
    register(&f.store, vec![subscription("mail")])
        .await
        .unwrap();
    f.put(vec![event(2)]).await;
    let head = f.take("mail").await;
    let replay = (subscription("mail").into(), Replay::new(1..=1));
    assert_eq!(f.store.call(replay, Journal::replay).await.unwrap(), 1);
    assert!(
        f.store
            .claim(vec![slots("mail")], usize::MAX)
            .await
            .unwrap()
            .claimed
            .is_empty()
    );
    f.finish(head.lease, success()).await;
    assert_eq!(f.take("mail").await.lease.seq, 1);
}

#[tokio::test]
async fn replay_by_default_restores_discarded_but_not_completed_deliveries() {
    let f = Fixture::new().await;
    register(&f.store, vec![subscription("mail")])
        .await
        .unwrap();
    f.put(vec![event(1), event(2)]).await;
    f.finish(f.take("mail").await.lease, success()).await;
    let second = f.take("mail").await;
    f.store.release(second.lease.clone());

    f.store
        .call(
            (Subscription::from(subscription("mail")), None),
            Journal::remove,
        )
        .await
        .unwrap();

    register(&f.store, vec![subscription("mail")])
        .await
        .unwrap();
    let replay = (subscription("mail").into(), Replay::new(1..=2));
    assert_eq!(f.store.call(replay, Journal::replay).await.unwrap(), 1);

    let job = f.take("mail").await;
    assert_eq!(job.lease.seq, second.lease.seq);
    assert!(job.lease.run > second.lease.run);
}
