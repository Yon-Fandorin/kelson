use std::time::{Duration, UNIX_EPOCH};

use sqlx::{query_as, query_scalar};
use tokio::time::Instant;

use super::*;
use crate::{
    postgres::{registration, tests::support::*, transaction::*},
    store::{ReadyAt, tests::registrations},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn earlier_work_replaces_reservations_but_not_pinned_heads() -> Result<()> {
    database(async |store| {
        registration::register(&store, Instant::now(), &registrations()).await?;
        let mut tx = begin(&store.pool).await?;

        let job = |id| message(id, 0, Some("a"));
        let mut later = job(1);
        later.visible_at = Some(ReadyAt {
            wall: UNIX_EPOCH + Duration::from_secs(8_000_000_000),
            monotonic: None,
        });

        later.expires_at = Some(UNIX_EPOCH + Duration::from_secs(8_000_000_001));
        append(&mut tx, &[later]).await?;

        let schedule: (i64, i64) = query_as("SELECT ready, expires FROM kelson_message.deliveries")
            .fetch_one(&mut *tx)
            .await?;
        assert_eq!(
            schedule,
            (8_000_000_000_000_000_000, 8_000_000_001_000_000_000)
        );

        append(&mut tx, &[job(2), job(3), message(4, 0, None)]).await?;
        let heads = "SELECT seq FROM kelson_message.deliveries WHERE head ORDER BY seq";
        assert_eq!(
            query_scalar::<_, i64>(heads).fetch_all(&mut *tx).await?,
            [2, 4]
        );

        let grp: i64 = query_scalar("SELECT grp FROM kelson_message.deliveries LIMIT 1")
            .fetch_one(&mut *tx)
            .await?;

        assert!(place(&mut tx, &[(grp, b"a".to_vec(), i64::MAX, 1)], true).await?);
        assert!(!place(&mut tx, &[(grp, b"a".to_vec(), 0, 2)], true).await?);

        append(&mut tx, &[job(5)]).await?;
        promote(&mut tx, grp, b"a").await?;
        assert_eq!(
            query_scalar::<_, i64>(heads).fetch_all(&mut *tx).await?,
            [1, 4]
        );

        query(
            "UPDATE kelson_message.deliveries SET head = false,
               pinned = false, finished = 1 WHERE seq = 1",
        )
        .execute(&mut *tx)
        .await?;

        promote(&mut tx, grp, b"a").await?;
        assert_eq!(
            query_scalar::<_, i64>(heads).fetch_all(&mut *tx).await?,
            [2, 4]
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn placing_many_keys_uses_the_recipients_index_in_the_generic_plan() -> Result<()> {
    database(async |store| {
        let mut tx = begin(&store.pool).await?;
        sqlx::raw_sql(
            "INSERT INTO kelson_message.messages
                (id,kind,source,topic,version,correlation_id,created,appended,crc,body)
             SELECT gen_random_uuid(),'event','test','t',1,gen_random_uuid(),0,0,0,''
               FROM generate_series(1,2000);
             INSERT INTO kelson_message.deliveries
                (grp,seq,kind,topic,version,key,ord,ready,finished)
             SELECT 1,seq,kind,topic,version,int8send(seq),0,0,1 FROM kelson_message.messages;
             ANALYZE kelson_message.deliveries;
             UPDATE kelson_message.deliveries SET finished = NULL",
        )
        .execute(&mut *tx)
        .await?;

        let candidates = (1_i64..=2000)
            .map(|seq| (1, seq.to_be_bytes().to_vec(), 0, seq))
            .collect::<Vec<_>>();
        place(&mut tx, &candidates, false).await?;
        check_head_count(&mut tx, 2000).await?;

        indexes(&mut tx, PLACE, &["recipients"]).await
    })
    .await
}
