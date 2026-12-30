//! Checks how the writer batches requests and handles timeouts.

use std::{
    pin::pin,
    sync::{Arc, Barrier},
    time::{Duration, UNIX_EPOCH},
};

use tokio::time::{self, advance, pause, timeout};

use super::{super::open_with_clock, fixture::*};
use crate::{
    Kind, MAX_PAYLOAD, Status,
    sqlite::{
        gate::Gate,
        journal::Journal,
        request::{Policy, Request},
    },
    store::{Commit, Entry, Finish, LOCK_WAIT, Outcome, Store, Submit},
    tests::tempdir,
};

#[tokio::test]
async fn only_new_submissions_time_out_while_waiting_for_the_write_lock() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    let lease = f.take(GROUP).await.lease;
    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    pause();

    let mut finish = Box::pin(f.finish(lease, success()));
    let mut send = Box::pin(f.store.submit(new(vec![command(2)])));
    assert!(poll(finish.as_mut()).is_pending());
    assert!(poll(send.as_mut()).is_pending());
    advance(Duration::from_secs(5)).await;
    assert_eq!(send.await.unwrap_err().kind(), Kind::Unavailable);
    assert!(poll(finish.as_mut()).is_pending());
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(finish.await, Status::Succeeded);
    assert_eq!(f.status(2).await, None);
}

#[tokio::test]
async fn a_submission_cannot_time_out_after_writing_starts() {
    let dir = tempdir().unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let wait = barrier.clone();
    let store = open_with_clock(
        dir.path(),
        true,
        Arc::new(move || {
            wait.wait();
            wait.wait();

            UNIX_EPOCH
        }),
    )
    .await
    .unwrap();

    pause();
    let mut send = Box::pin(store.submit(new(vec![event(1)])));
    assert!(poll(send.as_mut()).is_pending());
    barrier.wait();
    advance(Duration::from_secs(6)).await;
    let pending = poll(send.as_mut()).is_pending();
    barrier.wait();
    assert!(pending);
    send.await.unwrap();
}

#[tokio::test]
async fn abandoned_claims_are_released_after_the_reply_was_sent() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut take = Box::pin(f.store.claim(vec![slots(GROUP)], usize::MAX));
    assert!(poll(take.as_mut()).is_pending());
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(f.status(1).await, Some(Status::Running));

    drop(take);
    let job = f.take(GROUP).await;
    assert_eq!((job.lease.run, job.interruptions), (2, 0));
}

#[tokio::test]
async fn a_batch_uses_savepoints_and_splits_at_the_byte_limit() {
    let f = Fixture::new().await;
    let commits = || {
        f.db()
            .query_one("SELECT commits FROM journal", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };

    let before = commits();

    let barrier = Arc::new(Barrier::new(2));
    let mut block = Box::pin(f.store.call(barrier.clone(), |_, wait: &Arc<Barrier>| {
        wait.wait();
        wait.wait();

        Ok(())
    }));

    assert!(poll(block.as_mut()).is_pending());
    barrier.wait();

    let large = |start| {
        (start..start + 5)
            .map(|n| Entry {
                body: vec![0; MAX_PAYLOAD].into(),
                ..command(n)
            })
            .collect()
    };

    let mut requests = [
        vec![command(1)],
        vec![command(2), command(1)],
        large(3),
        large(8),
    ]
    .map(|messages| Box::pin(f.store.submit(new(messages))));
    for task in &mut requests {
        assert!(poll(task.as_mut()).is_pending());
    }

    barrier.wait();
    block.await.unwrap();

    for (index, task) in requests.into_iter().enumerate() {
        assert_eq!(task.await.is_err(), index == 1);
    }

    assert_eq!(f.status(2).await, None);
    assert_eq!(commits() - before, 2);

    let mut batch = large(20);
    batch.extend(large(25));
    let error = f.store.submit(new(batch)).await.unwrap_err();
    assert!(error.to_string().contains("8 MiB"));
    assert_eq!(f.status(20).await, None);
}

#[tokio::test]
async fn the_commit_number_distinguishes_a_lost_reply_from_a_rollback() {
    for saved in [false, true] {
        let f = Fixture::new().await;
        let mut inserted = pin!(f.store.changed().notified());
        f.put(vec![command(1)]).await;
        assert!(poll(inserted.as_mut()).is_ready());
        let claim = f.take(GROUP).await;
        f.store
            .call(saved, |journal, saved| {
                journal.fail_commit.set(Some(*saved));

                Ok(())
            })
            .await
            .unwrap();

        let result = Finish {
            lease: claim.lease,
            block_key: false,
            outcome: Outcome::Succeeded(vec![command(2)]),
        };

        let mut follow_up = pin!(f.store.changed().notified());
        let commits = f.store.finish(vec![result]).await.unwrap();
        assert!(poll(follow_up.as_mut()).is_ready());
        assert_eq!(f.status(2).await, Some(Status::Pending));
        assert!(matches!(
            commits[..],
            [Commit::Stored {
                status: Status::Succeeded,
                ..
            }]
        ));
        assert_eq!(f.status(1).await, Some(Status::Succeeded));
    }
}

#[tokio::test]
async fn the_writer_caps_the_number_of_requests_even_when_they_are_small() {
    let f = Fixture::new().await;
    let db = f.db();
    let commits = || {
        db.query_one("SELECT commits FROM journal", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };

    let before = commits();

    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut submissions = (1..=129)
        .map(|n| Box::pin(f.store.submit(new(vec![command(n)]))))
        .collect::<Vec<_>>();
    for request in &mut submissions {
        assert!(poll(request.as_mut()).is_pending());
    }

    db.execute_batch("ROLLBACK").unwrap();
    for request in submissions {
        request.await.unwrap();
    }

    assert_eq!(commits() - before, 2);
}

#[tokio::test]
async fn a_lost_claim_reply_returns_the_committed_run_without_reclaiming_it() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    f.store
        .call((), |journal, ()| {
            journal.fail_commit.set(Some(true));

            Ok(())
        })
        .await
        .unwrap();

    let claim = f.take(GROUP).await;
    assert_eq!((claim.lease.run, claim.interruptions), (1, 0));
    assert_eq!(f.finish(claim.lease, success()).await, Status::Succeeded);
}

#[tokio::test]
async fn a_rollback_refuses_new_submissions_but_retries_results_and_follow_ups() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    let lease = f.take(GROUP).await.lease;
    f.store
        .call((), |j, _| {
            j.fail_commit.set(Some(false));

            Ok(())
        })
        .await
        .unwrap();

    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut submit = Box::pin(f.store.submit(new(vec![command(2)])));
    let mut follow = Box::pin(f.store.submit(Submit::FollowUp(vec![command(3)])));
    let mut finish = Box::pin(f.finish(lease, success()));
    assert!(poll(submit.as_mut()).is_pending());
    assert!(poll(follow.as_mut()).is_pending());
    assert!(poll(finish.as_mut()).is_pending());

    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(submit.await.unwrap_err().kind(), Kind::Unavailable);
    follow.await.unwrap();
    assert_eq!(finish.await, Status::Succeeded);
    assert_eq!(f.status(2).await, None);
    assert_eq!(f.status(3).await, Some(Status::Pending));
}

#[tokio::test]
async fn the_writer_expires_unpolled_submissions_while_locked() {
    let f = Fixture::new().await;
    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let gate = Gate::new(time::Instant::now(), None);
    let reply = Request::send(
        f.store.tx.clone(),
        new(vec![command(1)]),
        Journal::submit,
        0,
        Policy::New(gate.clone()),
        |_, value| value,
    );
    assert_eq!(
        timeout(LOCK_WAIT, reply)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .kind(),
        Kind::Unavailable
    );
    assert!(gate.take());
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(f.status(1).await, None);
}

#[tokio::test]
async fn close_waits_for_queued_releases_and_unlocks_the_directory() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    let job = f.take(GROUP).await;
    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    f.store.release(job.lease);

    let mut closing = Box::pin(close(f.store));
    assert!(poll(closing.as_mut()).is_pending());
    db.execute_batch("ROLLBACK").unwrap();
    closing.await.unwrap();
    let store = open(f.dir.path(), false, f.clock).await.unwrap();
    let batch = store.claim(vec![slots(GROUP)], usize::MAX).await.unwrap();
    assert_eq!(batch.claimed[0].interruptions, 0);
}
