//! Checks cancellation while a command is waiting, running or being released.

use std::time::Duration;

use super::fixture::*;
use crate::{
    CancelDecision, Result, Status,
    store::{Outcome, Store},
};

#[tokio::test]
async fn cancellation_keeps_a_running_key_and_suppresses_rescheduling() {
    let f = Fixture::new().await;
    f.put(vec![command(1), command(2), command(3)]).await;
    let job = f.take(GROUP).await;
    for expected in [CancelDecision::Requested, CancelDecision::AlreadyRequested] {
        assert_eq!(f.store.cancel(id(1)).await.unwrap(), Some(expected));
    }

    assert_eq!(
        f.store.cancel(id(2)).await.unwrap(),
        Some(CancelDecision::Cancelled)
    );

    assert!(
        f.store
            .claim(vec![slots(GROUP)], usize::MAX)
            .await
            .unwrap()
            .claimed
            .is_empty()
    );

    assert_eq!(
        f.finish(job.lease, Outcome::Snoozed(Duration::ZERO)).await,
        Status::Cancelled
    );

    assert_eq!(f.take(GROUP).await.message.meta.id, id(3));
    assert_eq!(f.store.cancel(id(4)).await.unwrap(), None);
}

#[tokio::test]
async fn a_running_success_can_win_a_cancellation_request() {
    let f = Fixture::new().await;
    f.put(vec![command(1)]).await;
    let job = f.take(GROUP).await;
    assert_eq!(
        f.store.cancel(id(1)).await.unwrap(),
        Some(CancelDecision::Requested)
    );
    assert_eq!(f.finish(job.lease, success()).await, Status::Succeeded);
    assert_eq!(
        f.store.cancel(id(1)).await.unwrap(),
        Some(CancelDecision::TooLate)
    );
}

#[tokio::test]
async fn cancelled_leases_settle_on_release_or_restart() {
    let f = Fixture::new().await;
    f.put(vec![command(1), command(2), command(3)]).await;
    for n in 1..=2 {
        let job = f.take(GROUP).await;
        assert_eq!(
            f.store.cancel(id(n)).await.unwrap(),
            Some(CancelDecision::Requested)
        );
        if n == 1 {
            f.store.release(job.lease);
        }
    }

    let f = f.restart().await;
    assert_eq!(f.status(2).await, Some(Status::Cancelled));
    assert_eq!(f.take(GROUP).await.lease.seq, 3);
}

#[tokio::test]
async fn a_running_command_still_receives_cancellation_after_its_deadline() -> Result<()> {
    let f = Fixture::new().await;
    let mut job = command(1);
    job.expires_at = Some(at(1));
    f.put(vec![job]).await;
    let run = f.take(GROUP).await;
    f.advance(Duration::from_secs(1));
    assert_eq!(
        f.store.cancel(id(1)).await?,
        Some(CancelDecision::Requested)
    );

    f.clock.reset();
    assert_eq!(
        f.finish(run.lease, Outcome::Expired).await,
        Status::Cancelled
    );

    Ok(())
}
