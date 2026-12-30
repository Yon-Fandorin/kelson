use std::time::{Duration, UNIX_EPOCH};

use sqlx::{AssertSqlSafe, query, query_scalar, raw_sql};
use tokio::time::timeout;
use uuid::Uuid;

use super::support::{command, done, journal, slots};
use crate::{
    Error, PgStore, Result, Status,
    postgres::{
        attached::Attached,
        claim,
        lease::{TTL, renew},
        lock, recover,
        tests::fixture,
        transaction::begin,
    },
    store::{self, Commit, Outcome, Store},
    tests::{SECOND, Time},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn contract() -> Result<()> {
    journal(async |w| store::tests::check(&w, |d| w.shared.clock.get().unwrap().advance(d)).await)
        .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn concurrent_claims_and_takeover() -> Result<()> {
    journal(async |w| {
        let peer = Attached::new(PgStore::open(w.store.pool.clone()).await?.into());
        peer.shared.clock.get_or_init(Time::default);
        w.put(vec![command(1, "a"), command(2, "a"), command(3, "b")])
            .await?;
        let (a, b) = tokio::try_join!(w.claim(slots(1), 2), peer.claim(slots(1), 2))?;
        assert_eq!((a.claimed.len(), b.claimed.len()), (1, 1));
        let old = a.claimed[0].lease.clone();
        assert_ne!(old.seq, b.claimed[0].lease.seq);
        assert_ne!(a.claimed[0].message.meta.key, b.claimed[0].message.meta.key);
        assert_eq!(w.next_ready(vec![]).await?.unwrap().wall, UNIX_EPOCH + TTL);
        let lost = &a.claimed[0].signals.as_ref().unwrap().lost;
        peer.advance(20);
        renew(&peer.store, &peer.shared).await?;
        peer.advance(40);
        w.advance(60);
        let mut jobs = peer.claim(slots(2), 2).await?.claimed;
        assert_eq!(jobs.len(), 1);
        let new = jobs.pop().unwrap();
        assert_eq!(new.lease.seq, old.seq);
        assert_eq!(new.interruptions, 1);
        assert!(new.lease.run > old.run);
        renew(&w.store, &w.shared).await?;
        assert!(lost.is_cancelled());
        let mut stale = done(old);
        stale.outcome = Outcome::Succeeded(vec![command(4, "c")]);
        assert!(matches!(w.finish(vec![stale]).await?[..], [Commit::Lost]));
        assert_eq!(w.status(4).await?, None);
        assert_eq!(
            peer.settle(new.lease, Outcome::Succeeded(vec![])).await?,
            Status::Succeeded
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn reclaim_pages_skip_busy_keys() -> Result<()> {
    journal(async |w| {
        let mut jobs = (1..=129)
            .map(|i| {
                let mut job = command(i, "busy");
                if i == 129 {
                    job.meta.key = None;
                }

                job.expires_at = Some(UNIX_EPOCH + SECOND);

                job
            })
            .collect::<Vec<_>>();
        jobs.push(command(130, "free"));
        w.put(jobs).await?;
        timeout(SECOND, w.changed().notified()).await?;

        w.advance(1);
        let mut tx = begin(&w.store.pool).await?;
        lock::lock(&mut tx, [b"busy".as_slice()]).await?;

        let batch = timeout(2 * SECOND, w.claim(slots(1), 1)).await??;
        assert_eq!(batch.claimed[0].message.meta.id, Uuid::from_u128(130));
        assert!(batch.expired.is_empty());
        assert_eq!(w.status(129).await?, Some(Status::Pending));

        timeout(SECOND, w.changed().notified()).await?;
        assert_eq!(w.claim(slots(0), 0).await?.expired.len(), 1);
        assert_eq!(w.status(129).await?, Some(Status::Expired));
        assert_eq!(w.status(1).await?, Some(Status::Pending));

        assert_eq!(
            w.next_ready(slots(1)).await?.unwrap().wall,
            UNIX_EPOCH + SECOND + Duration::from_millis(100)
        );

        tx.rollback().await?;
        assert_eq!(w.claim(slots(0), 0).await?.expired.len(), 128);
        assert_eq!(w.status(1).await?, Some(Status::Expired));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn skip_locked_and_respect_batch_limit_with_busy_app_pool() -> Result<()> {
    journal(async |w| {
        let jobs = (1..=18).map(|i| command(i, &i.to_string())).collect();
        w.put(jobs).await?;
        let mut tx = begin(&w.store.pool).await?;
        query("SELECT 1 FROM kelson_message.deliveries WHERE seq=1 FOR UPDATE")
            .execute(&mut *tx)
            .await?;
        let mut held = Vec::new();
        for _ in 1..w.store.pool.options().get_max_connections() {
            held.push(w.store.pool.acquire().await?);
        }

        timeout(SECOND, async {
            let batch = w.claim(slots(20), usize::MAX).await?;
            assert_eq!(batch.claimed.len(), 16);
            assert_eq!(batch.claimed[0].lease.seq, 2);
            assert_eq!(
                w.next_ready(slots(1)).await?.unwrap().wall,
                UNIX_EPOCH + Duration::from_millis(100)
            );
            renew(&w.store, &w.shared).await?;
            let commits = w.finish(vec![done(batch.claimed[0].lease.clone())]).await?;
            assert!(matches!(commits[..], [Commit::Stored { .. }]));

            Ok::<_, Error>(())
        })
        .await??;

        tx.rollback().await?;
        w.take(1).await?;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn recovery_uses_both_partial_indexes() -> Result<()> {
    fixture::installed(async |pool| {
        raw_sql(
            "INSERT INTO kelson_message.messages
                 (id,kind,source,topic,version,correlation_id,created,appended,crc,body)
             SELECT gen_random_uuid(),'command','test','report.build',1,gen_random_uuid(),0,0,0,'{}'
               FROM generate_series(1,9000);
             INSERT INTO kelson_message.deliveries
                 (grp,seq,kind,topic,version,ord,ready,expires,finished,state)
             SELECT 1,seq,kind,topic,version,0,0,CASE WHEN seq%2=0 THEN
                        CASE WHEN seq<=5000 THEN 1 ELSE 9000000000000000000 END END,
                    CASE WHEN seq<=5000 THEN 1 END,
                    CASE WHEN seq<=5000 THEN 'done' ELSE 'pending' END
               FROM kelson_message.messages;
             ANALYZE kelson_message.deliveries",
        )
        .execute(&pool)
        .await?;

        let plan = query_scalar::<_, String>(AssertSqlSafe(format!(
            "EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF) {}",
            recover::RECOVER
        )))
        .bind(0_i64)
        .bind(0_i64)
        .fetch_all(&pool)
        .await?
        .join("\n");

        assert!(
            plan.contains("leases")
                && plan.contains("deadlines")
                && !plan.contains("deliveries_pkey"),
            "{plan}"
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_new_message_column_preserves_prepared_claim_and_recovery_queries() -> Result<()> {
    journal(async |w| {
        w.put(vec![
            command(1, "a"),
            command(2, "b"),
            command(3, "c"),
            command(4, "d"),
        ])
        .await?;

        // Keep both queries on the same connection across the schema change.
        let mut tx = begin(w.store.worker()).await?;
        let routes = slots(1);
        for seq in [1_i64, 3] {
            if seq == 3 {
                query("ALTER TABLE kelson_message.messages ADD COLUMN extra text")
                    .execute(&mut *tx)
                    .await?;
            }

            query("UPDATE kelson_message.deliveries SET expires = 0 WHERE seq = $1")
                .bind(seq)
                .execute(&mut *tx)
                .await?;
            let recovered = recover::recover(&mut tx, &routes, (0, 0)).await?;
            assert_eq!(recovered.expired[0].meta.seq, Some(seq as u64));
            let (claimed, _) = claim::take(&mut tx, &routes, 1).await?;
            assert_eq!(claimed[0].lease.seq, seq as u64 + 1);
        }

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn idle_scan_uses_three_queries_for_one_or_ten_routes() -> Result<()> {
    journal(async |w| {
        let mut tx = begin(w.store.worker()).await?;
        // Count only the scan, excluding transaction control and the transaction ID lookup.
        let count = "SELECT sum(generic_plans+custom_plans)::bigint FROM pg_prepared_statements";
        for n in [1, 10] {
            let mut routes = vec![slots(1).remove(0); n];
            for (i, slot) in routes.iter_mut().enumerate() {
                slot.version += i as u32;
            }

            let before: i64 = query_scalar(count).fetch_one(&mut *tx).await?;
            recover::recover(&mut tx, &routes, (0, 0)).await?;
            claim::take(&mut tx, &routes, 16).await?;
            assert!(claim::next_ready(&mut tx, &routes).await?.is_none());
            let after: i64 = query_scalar(count).fetch_one(&mut *tx).await?;
            assert_eq!(after - before - 1, 3);
        }

        Ok(())
    })
    .await
}
