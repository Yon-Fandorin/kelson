//! Checks the order in which concurrent batches lock their keys.

use tokio::time::Instant;
use uuid::Uuid;

use super::*;
use crate::{
    postgres::{registration, tests::support::*, transaction::begin},
    store::tests::registrations,
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn an_application_lock_does_not_block_the_same_key_bucket() -> Result<()> {
    database(async |store| {
        let mut app = begin(&store.pool).await?;
        query("SELECT pg_advisory_xact_lock(4, $1)")
            .bind(bucket(b"a"))
            .execute(&mut *app)
            .await?;
        let mut journal = begin(&store.pool).await?;
        assert!(try_lock(&mut journal, b"a").await?);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn opposite_batches_lock_the_lowest_bucket_first() -> Result<()> {
    database(async |store| {
        registration::register(&store, Instant::now(), &registrations()).await?;
        let mut keys = ["x", "y"];
        keys.sort_by_key(|k| bucket(k.as_bytes()));
        let [low, high] = keys;

        let mut tx = begin(&store.pool).await?;
        lock(&mut tx, [low.as_bytes()]).await?;
        let mut other = begin(&store.pool).await?;
        assert!(!try_lock(&mut other, low.as_bytes()).await?);

        let reversed = [message(4, 0, Some(high)), message(3, 0, Some(low))];
        let second = append(&mut other, &reversed);
        tokio::pin!(second);
        tokio::select! {
            value = &mut second => panic!("second batch skipped a locked key: {value:?}"),
            ready = waiting(&mut tx, KEY) => ready?,
        }

        assert!(try_lock(&mut tx, high.as_bytes()).await?);
        append(
            &mut tx,
            &[message(1, 0, Some(low)), message(2, 0, Some(high))],
        )
        .await?;

        tx.commit().await?;
        let stored = second.await?;
        assert_eq!(stored[0].id, Uuid::from_u128(4));
        assert_eq!(stored[1].id, Uuid::from_u128(3));
        assert!(stored[0].seq < stored[1].seq);

        Ok(())
    })
    .await
}
