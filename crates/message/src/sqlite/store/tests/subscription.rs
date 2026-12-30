//! Checks how subscription changes affect routing and retries.

use std::time::{Duration, UNIX_EPOCH};

use super::fixture::*;
use crate::{
    Kind, MessageKind, Subscription,
    sqlite::journal::Journal,
    store::{Registration, Slots, Store},
};

#[tokio::test]
async fn subscription_registration_is_additive_and_matches_the_version() {
    let f = Fixture::with_route(subscription(GROUP)).await;
    f.put(vec![event(1)]).await;
    f.advance(Duration::from_secs(1));
    let mut other = subscription("v2");
    other.version = 2;
    register(&f.store, vec![subscription("mail"), other])
        .await
        .unwrap();
    f.put(vec![event(2)]).await;

    let subs = f.store.call((), Journal::subscriptions).await.unwrap();
    assert_eq!(
        subs.iter().map(|(s, _)| s.pending).collect::<Vec<_>>(),
        [2, 1, 0]
    );
    assert_eq!(subs[0].0.oldest, Some(UNIX_EPOCH));
    assert_eq!(subs[0].0.seen, UNIX_EPOCH);
    assert_eq!(subs[1].0.seen, at(1));

    assert_eq!(f.take("mail").await.message.meta.id, id(2));

    assert_eq!(
        f.take_slot(Slots {
            kind: MessageKind::Event,
            ..slots(GROUP)
        })
        .await
        .message
        .meta
        .id,
        id(1)
    );

    let mut unknown = command(3);
    unknown.meta.version = 2;
    assert_eq!(
        f.store.submit(new(vec![unknown])).await.unwrap_err().kind(),
        Kind::FailedPrecondition
    );
}

#[tokio::test]
async fn removing_a_route_releases_its_key_across_topics() {
    let f = Fixture::new().await;
    let mut other = subscription(GROUP);
    other.topic = "other";
    register(&f.store, vec![other]).await.unwrap();
    let mut first = event(1);
    first.meta.topic = "other";
    f.put(vec![first, command(2)]).await;

    assert!(
        f.store
            .claim(vec![slots(GROUP)], usize::MAX)
            .await
            .unwrap()
            .claimed
            .is_empty()
    );

    let other = Registration {
        topic: "other",
        ..subscription(GROUP)
    };

    assert_eq!(
        f.store
            .call((Subscription::from(other), None), Journal::remove)
            .await
            .unwrap(),
        1
    );
    assert_eq!(f.take(GROUP).await.message.meta.id, id(2));
}

#[tokio::test]
async fn an_old_command_route_does_not_receive_events() {
    let f = Fixture::new().await.restart().await;
    assert!(register(&f.store, vec![subscription(GROUP)]).await.is_err());
    register(&f.store, vec![subscription("mail")])
        .await
        .unwrap();
    f.put(vec![event(1)]).await;
    assert_eq!(f.take("mail").await.message.meta.id, id(1));
    assert!(
        f.store
            .claim(vec![slots(GROUP)], usize::MAX)
            .await
            .unwrap()
            .claimed
            .is_empty()
    );
}

#[tokio::test]
async fn retry_requires_a_matching_subscription() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    f.finish(f.take(GROUP).await.lease, dead()).await;
    f.store
        .call((Subscription::from(command_route()), None), Journal::remove)
        .await
        .unwrap();
    let retry = || f.store.call((GROUP.to_owned(), id(1)), Journal::retry_dead);
    assert_eq!(retry().await.unwrap_err().kind(), Kind::FailedPrecondition);

    register(&f.store, vec![subscription(GROUP)]).await.unwrap();
    assert_eq!(retry().await.unwrap_err().kind(), Kind::FailedPrecondition);
    f.store
        .call(
            (Subscription::from(subscription(GROUP)), None),
            Journal::remove,
        )
        .await
        .unwrap();
    register(&f.store, vec![command_route()]).await.unwrap();
    retry().await.unwrap();
    assert_eq!(f.take(GROUP).await.message.meta.id, id(1));
}
