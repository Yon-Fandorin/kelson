//! Checks message timestamps and checksums when the clock moves backwards.

use sqlx::query;
use tokio::time::Instant;

use super::*;
use crate::{
    postgres::{registration, tests::support::*, transaction::begin},
    store::tests::registrations,
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn clock_regression_is_local_to_the_key_and_does_not_delay_readiness() -> Result<()> {
    database(async |store| {
        registration::register(&store, Instant::now(), &registrations()).await?;

        let mut tx = begin(&store.pool).await?;
        append(&mut tx, &[message(1, 1, Some("a"))]).await?;
        query("UPDATE kelson_message.messages SET appended = $1")
            .bind(i64::MAX)
            .execute(&mut *tx)
            .await?;

        let same = message(2, 0, Some("a"));
        append(&mut tx, &[same.clone(), message(3, 0, Some("b"))]).await?;

        let rows: Vec<(i64, i64, i64)> = query_as(
            "SELECT appended, ready, crc FROM kelson_message.messages
             JOIN kelson_message.deliveries USING(seq) WHERE seq > 1 ORDER BY seq",
        )
        .fetch_all(&mut *tx)
        .await?;

        let crc = checksum(&same, same.meta.topic, 0, i64::MAX, None, None);
        assert_eq!(rows[0], (i64::MAX, rows[1].0, i64::from(crc)));
        assert!(rows[1].0 < i64::MAX);

        Ok(())
    })
    .await
}
