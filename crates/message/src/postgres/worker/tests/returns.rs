//! Checks lease returns after a dropped reply, late confirmation or failed release.

use std::time::{Duration, UNIX_EPOCH};

use sqlx::query;
use tokio::{
    task::yield_now,
    time::{Instant, timeout},
};
use uuid::Uuid;

use super::support::{command, done, journal, slots};
use crate::{
    CancelDecision, Result, Status,
    postgres::{
        claim,
        lease::{TTL, renew},
        lock,
        receipt::Receipt,
        tests::support::inject,
        transaction::begin,
    },
    store::{Batch, Commit, Store},
    tests::SECOND,
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn abandoned_reply_and_expired_lease() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a")]).await?;
        let copy = w.clone();
        let reply = tokio::spawn(async move { copy.receive(slots(1), 1).await });
        while !reply.is_finished() {
            yield_now().await;
        }

        assert_eq!(w.status(1).await?, Some(Status::Running));
        drop(reply);
        w.flush().await?;
        assert_eq!(w.status(1).await?, Some(Status::Pending));

        let job = w.take(1).await?;
        let lease = job.lease;
        let lost = &job.signals.unwrap().lost;

        w.advance(60);
        assert_eq!(
            w.next_ready(vec![]).await?.unwrap().wall,
            UNIX_EPOCH + TTL + Duration::from_millis(100)
        );

        renew(&w.store, &w.shared).await?;
        assert!(lost.is_cancelled());
        assert!(matches!(
            w.finish(vec![done(lease)]).await?[..],
            [Commit::Lost]
        ));

        let next = w.take(1).await?;
        assert_eq!((next.interruptions, next.message.meta.attempt), (1, 1));
        assert_eq!(
            w.cancel(Uuid::from_u128(1)).await?,
            Some(CancelDecision::Requested)
        );

        w.release(next.lease);
        assert!(w.claim(slots(1), 1).await?.claimed.is_empty());
        assert_eq!(w.status(1).await?, Some(Status::Cancelled));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn return_bypasses_a_busy_key_and_reports_expiry_on_claim() -> Result<()> {
    journal(async |w| {
        let mut job = command(1, "busy");
        job.expires_at = Some(UNIX_EPOCH + SECOND);
        w.put(vec![job, command(2, "free")]).await?;
        let lease = w.take(1).await?.lease;
        let mut tx = begin(&w.store.pool).await?;
        lock::lock(&mut tx, [b"busy".as_slice()]).await?;
        w.advance(1);
        w.release(lease);
        timeout(SECOND, w.flush()).await??;
        w.take(2).await?;
        tx.rollback().await?;
        let batch = w.claim(slots(0), 0).await?;
        assert_eq!(batch.expired.len(), 1);
        assert_eq!(batch.expired[0].meta.id, Uuid::from_u128(1));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_failed_return_does_not_reject_the_next_submission() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a")]).await?;
        let lease = w.take(1).await?.lease;
        query("ALTER TABLE kelson_message.deliveries ADD CHECK (run=0 OR lease_until IS NOT NULL)")
            .execute(&w.store.pool)
            .await?;
        w.release(lease);
        w.put(vec![command(2, "b")]).await?;
        assert_eq!(w.status(1).await?, Some(Status::Running));
        assert_eq!(w.status(2).await?, Some(Status::Pending));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_late_claim_confirmation_returns_the_lease() -> Result<()> {
    journal(async |w| {
        w.put(vec![command(1, "a")]).await?;
        let mut tx = begin(w.store.worker()).await?;
        inject(&mut tx, w.shared.clock.get().unwrap()).await?;
        let (claimed, _) = claim::take(&mut tx, &slots(1), 1).await?;
        tx.commit().await?;
        assert_eq!(claimed.len(), 1);
        let mut receipt = Receipt {
            worker: w.clone(),
            batch: Batch {
                claimed,
                expired: vec![],
            },
        };

        receipt.track(Instant::now() - TTL);
        assert!(receipt.batch.claimed.is_empty());
        assert_eq!(w.take(1).await?.interruptions, 0);

        Ok(())
    })
    .await
}
