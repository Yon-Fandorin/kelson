use std::{mem, sync::Arc, time::Duration};

use tracing::{Dispatch, dispatcher};

use super::fixture::*;
use crate::{
    Error, Kind, Ordering, Result, Status,
    journal::time,
    store::{self, Commit, Finish, Lease, Outcome, ReadyAt, Registration, Slots, Store},
};

#[tokio::test]
async fn shared_contract() {
    let f = Fixture::new().await;
    register(&f.store, store::tests::registrations().into())
        .await
        .unwrap();
    store::tests::check(&f.store, |d| f.advance(d))
        .await
        .unwrap();
}

#[tokio::test]
async fn restart_preserves_headers_and_counts_only_interrupted_runs() {
    let f = Fixture::new().await;
    f.put(vec![command(1), command(2)]).await;
    let first = f.take(GROUP).await;
    let f = f.restart().await;
    let again = f.take(GROUP).await;
    assert_eq!(again.interruptions, 1);
    assert!(again.lease.run > first.lease.run);
    assert_eq!(again.message.body.as_ref(), b"{}");
    let meta = again.message.meta;
    assert_eq!((meta.id, meta.attempt, meta.seq), (id(1), 1, Some(1)));
    assert_eq!(meta.source, "test");
    assert_eq!(
        (meta.correlation_id, meta.causation_id),
        (id(42), Some(id(43)))
    );

    f.store.release(again.lease);
    let f = f.restart().await;
    assert_eq!(f.take(GROUP).await.interruptions, 1);
}

#[tokio::test]
async fn retry_and_snooze_keep_the_key_but_only_retry_spends_an_attempt() {
    let f = Fixture::new().await;
    f.put(vec![command(1), command(2)]).await;
    let wait = Duration::from_secs(10);
    let retry = Outcome::Retry {
        delay: wait,
        error: Arc::new(Error::msg("again").to_record()),
    };

    assert_eq!(
        f.finish(f.take(GROUP).await.lease, retry).await,
        Status::Failed
    );

    assert!(
        f.store
            .claim(vec![slots(GROUP)], usize::MAX)
            .await
            .unwrap()
            .claimed
            .is_empty()
    );

    f.advance(wait);
    let job = f.take(GROUP).await;
    assert_eq!(job.message.meta.attempt, 2);
    assert_eq!(
        f.finish(job.lease, Outcome::Snoozed(wait)).await,
        Status::Snoozed
    );

    let f = f.restart().await;
    assert_eq!(
        f.store
            .next_ready(vec![slots(GROUP)])
            .await
            .unwrap()
            .unwrap()
            .wall,
        at(20)
    );

    f.advance(wait);
    let job = f.take(GROUP).await;
    assert_eq!((job.message.meta.id, job.message.meta.attempt), (id(1), 2));
}

#[tokio::test]
async fn deadlines_apply_without_free_slots_and_before_committing_outputs() {
    let f = Fixture::new().await;
    let mut first = command(1);
    first.expires_at = Some(at(1));
    let mut second = command(2);
    second.expires_at = Some(at(1));
    f.put(vec![first, second, command(3)]).await;

    let job = f.take(GROUP).await;
    assert_eq!(
        f.store.next_ready(vec![]).await.unwrap().unwrap().wall,
        at(1)
    );

    f.advance(Duration::from_secs(1));
    let batch = f
        .store
        .claim(
            vec![Slots {
                available: 0,
                ..slots(GROUP)
            }],
            usize::MAX,
        )
        .await
        .unwrap();
    assert_eq!(batch.expired.len(), 1);
    assert_eq!(batch.expired[0].meta.id, id(2));

    assert_eq!(
        f.finish(job.lease, Outcome::Succeeded(vec![command(4)]))
            .await,
        Status::Expired
    );

    assert_eq!(f.status(4).await, None);
    assert_eq!(f.take(GROUP).await.lease.seq, 3);
}

#[tokio::test]
async fn a_policy_change_only_affects_new_deliveries() {
    let f = Fixture::new().await;
    f.put(vec![command(1), command(2)]).await;
    register(
        &f.store,
        vec![Registration {
            ordering: Ordering::None,
            ..command_route()
        }],
    )
    .await
    .unwrap();
    let f = f.restart().await;

    f.put(vec![command(3)]).await;
    let batch = f.store.claim(vec![slots(GROUP)], usize::MAX).await.unwrap();
    assert_eq!(batch.claimed.len(), 2);
    assert_eq!(batch.claimed[1].message.meta.id, id(3));
    assert_eq!(batch.claimed[1].message.meta.key.as_deref(), Some("a"));

    let results = batch
        .claimed
        .into_iter()
        .map(|job| Finish {
            lease: job.lease,
            block_key: true,
            outcome: Outcome::Succeeded(vec![command(1)]),
        })
        .collect();

    let commits = f.store.finish(results).await.unwrap();
    assert!(matches!(
        commits.as_slice(),
        [
            Commit::Stored {
                status: Status::Dead,
                blocks_key: true,
                ..
            },
            Commit::Stored {
                status: Status::Dead,
                blocks_key: false,
                ..
            }
        ]
    ));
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
async fn delays_saturate_and_rejected_outputs_do_not_undo_other_results() {
    let f = Fixture::with_route(Registration {
        ordering: Ordering::None,
        ..command_route()
    })
    .await;
    f.advance(Duration::from_secs(1));
    f.put((1..=4).map(command).collect()).await;
    let mut jobs = f
        .store
        .claim(vec![slots(GROUP)], usize::MAX)
        .await
        .unwrap()
        .claimed
        .into_iter();

    let mut next = |outcome| Finish {
        lease: jobs.next().unwrap().lease,
        block_key: false,
        outcome,
    };

    let first = next(success());
    let invalid = Finish {
        lease: Lease {
            seq: u64::MAX,
            ..first.lease.clone()
        },
        block_key: false,
        outcome: success(),
    };

    let commits = f
        .store
        .finish(vec![
            first,
            next(Outcome::Snoozed(Duration::MAX)),
            next(Outcome::Retry {
                delay: Duration::from_nanos(i64::MAX as u64),
                error: Arc::new(Error::msg("retry").to_record()),
            }),
            next(Outcome::Succeeded(vec![command(5), command(1)])),
            invalid,
        ])
        .await
        .unwrap();

    assert!(matches!(commits[4], Commit::Lost));
    assert!(
        matches!(&commits[3], Commit::Stored{replacement:Some(e),..} if e.kind==Kind::AlreadyExists)
    );
    assert_eq!(f.status(1).await, Some(Status::Succeeded));
    assert_eq!(f.status(2).await, Some(Status::Snoozed));
    assert_eq!(f.status(3).await, Some(Status::Failed));
    assert_eq!(f.status(4).await, Some(Status::Dead));
    assert_eq!(f.status(5).await, None);

    assert_eq!(
        f.store
            .next_ready(vec![slots(GROUP)])
            .await
            .unwrap()
            .unwrap()
            .wall,
        time(i64::MAX)
    );
}

#[tokio::test]
async fn a_blocked_head_does_not_expire() {
    let f = Fixture::new().await;
    let mut first = command(1);
    first.expires_at = Some(at(1));
    f.put(vec![first, command(2)]).await;
    f.complete(f.take(GROUP).await.lease, dead(), true).await;
    f.advance(Duration::from_secs(1));
    let batch = f.store.claim(vec![slots(GROUP)], usize::MAX).await.unwrap();
    assert!(batch.expired.is_empty() && batch.claimed.is_empty());
    assert_eq!(f.status(1).await, Some(Status::Dead));
}

#[tokio::test]
async fn a_completed_attempt_breaks_the_interruption_streak() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    f.take(GROUP).await;
    let f = f.restart().await;
    let claim = f.take(GROUP).await;
    assert_eq!(claim.interruptions, 1);
    f.finish(claim.lease, Outcome::Snoozed(Duration::ZERO))
        .await;
    assert_eq!(f.take(GROUP).await.interruptions, 0);
}

#[tokio::test]
async fn clock_reversal_does_not_reorder_a_key() {
    let f = Fixture::new().await;
    f.advance(Duration::from_secs(5));
    f.put(vec![command(1)]).await;
    f.clock.reset();
    f.put(vec![command(2)]).await;
    f.advance(Duration::from_secs(5));
    assert_eq!(f.take(GROUP).await.message.meta.id, id(1));
}

#[tokio::test]
async fn a_clock_reversal_cannot_displace_a_started_scheduled_head() -> Result<()> {
    let f = Fixture::new().await;
    let mut first = command(1);
    first.visible_at = Some(ReadyAt {
        wall: at(10),
        monotonic: None,
    });

    f.put(vec![first]).await;

    f.advance(Duration::from_secs(10));
    let running = f.take(GROUP).await;
    f.clock.reset();
    f.put(vec![command(2)]).await;
    assert!(
        f.store
            .claim(vec![slots(GROUP)], usize::MAX)
            .await?
            .claimed
            .is_empty()
    );

    f.finish(running.lease, success()).await;
    assert_eq!(f.take(GROUP).await.message.meta.id, id(2));

    Ok(())
}

#[tokio::test]
async fn corrupt_originals_do_not_stall_other_deliveries() {
    let (_guard, warnings) = store::tests::dead_warnings();
    let f = Fixture::new().await;
    let mut expired = command(1);
    expired.expires_at = Some(at(1));
    f.put(vec![expired, command(2), command(3), command(4)])
        .await;

    f.db()
        .execute("UPDATE messages SET source = 'changed' WHERE seq < 3", [])
        .unwrap();
    f.db()
        .execute(
            "UPDATE messages SET correlation_id = X'00' WHERE seq = 3",
            [],
        )
        .unwrap();

    f.advance(Duration::from_secs(1));
    f.store
        .call(
            dispatcher::get_default(Clone::clone),
            |journal, subscriber: &Dispatch| {
                // The writer thread logs the warnings that this test counts.
                mem::forget(dispatcher::set_default(subscriber));
                journal.fail_commit.set(Some(false));

                Ok(())
            },
        )
        .await
        .unwrap();
    let batch = f.store.claim(vec![slots(GROUP)], 1).await.unwrap();
    assert_eq!(batch.claimed.len(), 1);
    assert_eq!(batch.claimed[0].message.meta.id, id(4));
    assert_eq!(warnings(), 3);
    for n in [1, 2, 3] {
        assert_eq!(f.status(n).await, Some(Status::Dead));
    }

    assert_eq!(
        f.db()
            .query_one(
                "SELECT count(*) FROM failures WHERE error LIKE '%checksum%'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
}
