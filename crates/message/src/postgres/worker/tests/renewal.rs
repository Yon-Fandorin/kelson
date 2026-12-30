use sqlx::query_scalar;
use tokio::{
    task::yield_now,
    time::{self, Instant, timeout},
};
use uuid::Uuid;

use super::support::{command, done, journal, two_waiters};
use crate::{
    CancelDecision, Result, Status,
    postgres::{
        finish,
        lease::{PERIOD, renew},
        lock,
        tests::support::inject,
        transaction::begin,
    },
    store::{Commit, LeaseSignals, Outcome, Store, Submit},
    tests::SECOND,
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn cancellation_renewal_and_lock_skipping() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a"), command(2, "b"), command(3, "c")])
            .await?;
        let held = w.take(1).await?;
        let running = w.take(2).await?;
        let last = w.take(3).await?.lease;
        let LeaseSignals { cancel, lost, .. } = &*running.signals.unwrap();
        let id = Uuid::from_u128(2);
        assert_eq!(w.cancel(id).await?, Some(CancelDecision::Requested));
        assert_eq!(w.cancel(id).await?, Some(CancelDecision::AlreadyRequested));
        assert_eq!(w.status(2).await?, Some(Status::Running));
        let mut tx = begin(w.store.worker()).await?;
        inject(&mut tx, w.shared.clock.get().unwrap()).await?;
        assert!(matches!(
            finish::settle(&mut tx, &done(held.lease.clone())).await?,
            Commit::Stored { .. }
        ));
        w.advance(20);
        assert!(!cancel.is_cancelled());
        time::pause();
        time::advance(20 * SECOND).await;
        time::resume();
        timeout(SECOND, cancel.cancelled()).await?;
        assert!(!lost.is_cancelled());
        assert!(!held.signals.unwrap().lost.is_cancelled());
        tx.commit().await?;
        assert_eq!(
            w.settle(running.lease, Outcome::Succeeded(vec![])).await?,
            Status::Succeeded
        );
        assert_eq!(
            w.cancel(Uuid::from_u128(3)).await?,
            Some(CancelDecision::Requested)
        );
        assert_eq!(
            w.settle(last, Outcome::Snoozed(SECOND)).await?,
            Status::Cancelled
        );
        assert_eq!(w.status(1).await?, Some(Status::Succeeded));
        assert_eq!(w.cancel(id).await?, Some(CancelDecision::TooLate));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn timed_out_finish_yields_to_other_keys_and_keeps_renewing() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a"), command(2, "b")]).await?;
        let first = done(w.take(1).await?.lease);
        let mut second = done(w.take(2).await?.lease);
        second.outcome = Outcome::Snoozed(SECOND);

        let mut tx = begin(&w.store.pool).await?;
        lock::lock(&mut tx, [b"a".as_slice()]).await?;
        // Reserve one connection so that a replacement of the other one is observable.
        let _busy = w.store.worker().acquire().await?;
        let pid = async || {
            query_scalar::<_, i32>("SELECT pg_backend_pid()")
                .fetch_one(w.store.worker())
                .await
        };

        let before = pid().await?;
        let commits = timeout(SECOND, w.finish(vec![first, second])).await??;
        assert_eq!(pid().await?, before);

        let [
            Commit::Deferred(first),
            Commit::Stored {
                status: Status::Snoozed,
                ..
            },
        ]: [Commit; 2] = commits.try_into().unwrap()
        else {
            panic!("unexpected completion replies")
        };

        assert!(matches!(first.outcome, Outcome::Succeeded(_)));
        assert_eq!(w.status(2).await?, Some(Status::Snoozed));

        w.advance(40);
        renew(&w.store, &w.shared).await?;
        w.advance(21);
        assert_eq!(w.status(1).await?, Some(Status::Running));

        tx.rollback().await?;
        assert!(matches!(
            w.finish_deferred(vec![first]).await?[..],
            [Commit::Stored {
                status: Status::Succeeded,
                ..
            }]
        ));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn waiting_follow_ups_leave_room_for_renewal() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "free")]).await?;
        let lease = w.take(1).await?.lease;
        let mut tx = begin(&w.store.pool).await?;
        lock::lock(&mut tx, [b"busy".as_slice()]).await?;
        let pending =
            [2, 3].map(|id| tokio::spawn(w.submit(Submit::FollowUp(vec![command(id, "busy")]))));
        timeout(2 * SECOND, two_waiters(&mut tx)).await??;
        assert!(w.store.worker().num_idle() > 0);
        w.advance(40);
        timeout(SECOND, renew(&w.store, &w.shared)).await??;
        w.advance(21);
        assert_eq!(w.status(1).await?, Some(Status::Running));
        tx.rollback().await?;
        for result in pending {
            result.await??;
        }

        assert_eq!(
            w.settle(lease, Outcome::Succeeded(vec![])).await?,
            Status::Succeeded
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn local_deadline_signals_loss_when_renewal_cannot_connect() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a")]).await?;
        let job = w.take(1).await?;
        let lost = &job.signals.unwrap().lost;
        let _a = w.store.worker().acquire().await?;
        let _b = w.store.worker().acquire().await?;
        w.shared.held().get_mut(&job.lease).unwrap().until = Instant::now() + PERIOD + SECOND;
        time::pause();
        time::advance(PERIOD).await;
        yield_now().await;
        assert!(!lost.is_cancelled());
        time::advance(2 * SECOND).await;
        time::resume();
        timeout(SECOND, lost.cancelled()).await?;
        assert!(w.shared.held().is_empty());

        Ok(())
    })
    .await
}
