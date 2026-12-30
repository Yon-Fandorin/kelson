use std::{cell::Cell, time::Duration};

use sqlx::{PgPool, query, query_scalar, raw_sql};
use tokio::time::timeout;
use uuid::Uuid;

use super::{committed, status};
use crate::{
    Kind, PgStore, Result,
    postgres::{tests::support::empty, transaction::begin},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn future_and_committed_transaction_ids() -> Result<()> {
    empty(async |pool| {
        PgStore::migrate(&pool).await?;

        // A recovered primary can see a transaction ID from the future.
        let future: String =
            query_scalar("SELECT (pg_current_xact_id()::text::bigint + 100000)::text")
                .fetch_one(&pool)
                .await?;
        assert!(!committed(|| &pool, &future, None).await?);

        let mut tx = begin(&pool).await?;
        raw_sql(
            "CREATE FUNCTION public.pg_is_in_recovery() RETURNS boolean
                 LANGUAGE sql AS 'SELECT true'; SET LOCAL search_path = public, pg_catalog",
        )
        .execute(&mut *tx)
        .await?;
        let error = status(&mut tx, &future, None).await.unwrap_err();
        assert_eq!(error.kind(), Kind::Unavailable);

        tx.commit().await?;
        // Confirmation must use the journal search path even without prepared statement caching.
        let options = (*pool.connect_options())
            .clone()
            .statement_cache_capacity(0)
            .options([("search_path", "public,pg_catalog")]);
        let uncached = PgPool::connect_lazy_with(options);

        assert!(
            !timeout(
                Duration::from_secs(1),
                committed(|| &uncached, &future, None)
            )
            .await??
        );

        let id = Uuid::from_u128(1);
        query(
            "INSERT INTO kelson_message.messages
            (id, kind, source, topic, version, correlation_id, created, appended, crc, body)
            VALUES ($1, 'command', 'test', 't', 1, $1, 0, 0, 0, '')",
        )
        .bind(id)
        .execute(&pool)
        .await?;

        let xid: String = query_scalar("SELECT pg_current_xact_id()::text")
            .fetch_one(&pool)
            .await?;
        assert!(committed(|| &pool, &xid, Some(id)).await?);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn pending_transaction_is_not_a_rollback() -> Result<()> {
    empty(async |pool| {
        let mut tx = begin(&pool).await?;
        let xid: String = query_scalar("SELECT pg_current_xact_id()::text")
            .fetch_one(&mut *tx)
            .await?;

        let probes = Cell::new(0);
        let status = committed(
            || {
                probes.set(probes.get() + 1);

                &pool
            },
            &xid,
            None,
        );
        tokio::pin!(status);
        assert!(
            timeout(Duration::from_millis(450), &mut status)
                .await
                .is_err()
        );

        assert!(probes.get() <= 4);

        tx.commit().await?;
        assert!(status.await?);

        pool.close().await;
        let failed = timeout(Duration::from_secs(1), committed(|| &pool, &xid, None))
            .await?
            .unwrap_err();
        assert!(failed.to_string().contains("cannot confirm"));

        Ok(())
    })
    .await
}
