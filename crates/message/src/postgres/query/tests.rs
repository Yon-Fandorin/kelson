use sqlx::{query_scalar, raw_sql};
use tokio::time::Instant;

use super::*;
use crate::{
    Error, Kind, Status,
    postgres::{
        tests::support::*,
        write::{Policy, write},
    },
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_late_page_reads_only_its_own_originals() -> Result<()> {
    journal(4000, async |store| {
        raw_sql(
            "INSERT INTO kelson_message.deliveries(grp,seq,kind,topic,version,ord,ready)
                 SELECT 1,seq,kind,topic,version,appended,0 FROM kelson_message.messages;
                 ANALYZE kelson_message.messages; ANALYZE kelson_message.deliveries",
        )
        .execute(&store.pool)
        .await?;

        let mut tx = store.pool.begin().await?;
        let page = jobs(&mut tx, &JobQuery::new("mail").after(3500).limit(50)).await?;
        assert_eq!((page.len(), page[0].seq), (50, 3501));

        let reads: i64 = query_scalar(
            "SELECT seq_tup_read + idx_tup_fetch FROM pg_stat_xact_user_tables
             WHERE relid = 'kelson_message.messages'::regclass",
        )
        .fetch_one(&mut *tx)
        .await?;
        assert_eq!(reads, 50);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pages_filter_before_limiting_and_report_the_latest_failure() -> Result<()> {
    journal(10, async |store| {
        raw_sql(
            "INSERT INTO kelson_message.deliveries
                 (grp, seq, kind, topic, version, ord, ready, state, lease_until, finished)
             SELECT 1, n, 'event', 'report', 1, n, 8000, state,
                    CASE n WHEN 1 THEN now() + interval '1 minute' WHEN 2 THEN now() END,
                    CASE WHEN n IN (3, 7, 8, 9, 10) THEN 0 END
             FROM unnest(ARRAY['pending','pending','done','failed','snoozed','blocked',
                               'dead','expired','cancelled','discarded'])
                  WITH ORDINALITY t(state,n)",
        )
        .execute(&store.pool)
        .await?;

        for (attempt, message) in [(2_i64, "last"), (1, "first")] {
            let record = Error::from_kind(Kind::Internal)
                .context(message)
                .to_record();
            query("INSERT INTO kelson_message.failures VALUES (1, 6, $1, 0, NULL, $2)")
                .bind(attempt)
                .bind(serde_json::to_string(&record)?)
                .execute(&store.pool)
                .await?;
        }

        write(
            || &store.pool,
            Policy::Admission(Instant::now(), None),
            &(),
            async |db, _| {
                let page = JobQuery::new("mail");
                let list = jobs(db, &page).await?;
                assert_eq!(
                    list.iter().map(|j| j.status).collect::<Vec<_>>(),
                    [
                        Status::Running,
                        Status::Pending,
                        Status::Succeeded,
                        Status::Failed,
                        Status::Snoozed,
                        Status::Dead,
                        Status::Dead,
                        Status::Expired,
                        Status::Cancelled,
                    ]
                );

                for job in &list {
                    let filter = page.clone().status(job.status).after(job.seq - 1).limit(1);
                    assert_eq!(jobs(db, &filter).await?[0].id, job.id);
                }

                let dead = jobs(db, &page.clone().status(Status::Dead).limit(1)).await?;
                assert_eq!(dead[0].seq, 6);
                assert!(dead[0].blocks_key);
                assert_eq!(dead[0].last_error.as_ref().unwrap().contexts, ["last"]);
                assert_eq!(dead[0].ready_at, time(8000));
                assert!(jobs(db, &page.after(u64::MAX)).await?.is_empty());

                indexes(db, JOBS, &["deliveries_pkey", "failures_pkey"]).await
            },
        )
        .await
    })
    .await
}
