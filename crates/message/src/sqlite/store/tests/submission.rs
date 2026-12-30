//! Checks the submission clock, key reuse and limits on outstanding commands.

use std::{num::NonZeroU64, sync::Arc, time::Duration};

use super::fixture::*;
use crate::{
    DeliveryPolicy, Kind, Result, Retention,
    dispatch::{Dispatch, Routes},
    journal::timestamp,
    sqlite::journal::Journal,
    store::{Accepted, Registration, Store, SubmissionKey, Submit},
    tests::{Build, Ignore, SECOND, Time},
};

#[tokio::test]
async fn the_journal_takes_the_app_clock_before_the_first_submission() -> Result<()> {
    let f = Fixture::new().await;
    let mut routes = Routes::default();
    routes.register::<Build>(GROUP, Ignore, DeliveryPolicy::default())?;
    let clock = Arc::new(Time::default());
    clock.advance(7 * SECOND);
    let app = Dispatch::with_journal("test", clock.clone(), routes, f.store.clone()).await?;

    clock.advance(SECOND);
    f.put(vec![app.encode(
        Build { id: 1 },
        None,
        Default::default(),
    )?])
    .await;

    let appended: i64 = f
        .db()
        .query_one("SELECT appended FROM journal", [], |r| r.get(0))?;
    assert_eq!(appended, timestamp(at(8))?);

    Ok(())
}

fn once(n: u128) -> Submit {
    Submit::New {
        messages: vec![command(n)],
        once: Some(SubmissionKey {
            scope: "reports".into(),
            key: "one".into(),
            fingerprint: Some(vec![1]),
        }),
        max_outstanding: NonZeroU64::new(1),
    }
}

#[tokio::test]
async fn submission_keys_survive_completion_but_not_pruning() {
    let f = Fixture::new().await;
    f.store.submit(once(1)).await.unwrap();
    assert!(
        matches!(f.store.submit(once(2)).await.unwrap(), Accepted::Existing(original) if original == id(1))
    );

    let mut different = once(2);
    if let Submit::New {
        once: Some(key), ..
    } = &mut different
    {
        key.fingerprint = None;
    }

    assert_eq!(
        f.store.submit(different).await.unwrap_err().kind(),
        Kind::AlreadyExists
    );

    f.finish(f.take(GROUP).await.lease, success()).await;
    let f = f.restart().await;

    assert!(matches!(
        f.store.submit(once(2)).await.unwrap(),
        Accepted::Existing(_)
    ));

    f.advance(Duration::from_hours(24));
    assert_eq!(
        f.store.prune(Retention::default()).await.unwrap().removed,
        1
    );

    let Accepted::Inserted(items) = f.store.submit(once(2)).await.unwrap() else {
        panic!()
    };

    assert_eq!(items[0].seq, 2);
}

#[tokio::test]
async fn the_limit_counts_running_and_blocked_commands_but_not_events() {
    let f = Fixture::new().await;
    let mut notification = event(2);
    notification.meta.topic = "other";
    register(
        &f.store,
        vec![Registration {
            topic: "other",
            ..subscription(GROUP)
        }],
    )
    .await
    .unwrap();
    f.put(vec![command(1), notification]).await;

    let first = f.take(GROUP).await;
    assert_eq!(
        f.store.submit(once(3)).await.unwrap_err().kind(),
        Kind::Unavailable
    );

    f.complete(first.lease, dead(), true).await;
    assert_eq!(
        f.store.submit(once(3)).await.unwrap_err().kind(),
        Kind::Unavailable
    );

    f.store
        .call((GROUP.to_owned(), id(1)), Journal::release_dead)
        .await
        .unwrap();
    f.store.submit(once(3)).await.unwrap();
}
