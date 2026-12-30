//! Opens and commits journal transactions within their time limits.

use std::time::Duration;

use sqlx::{AssertSqlSafe, PgConnection, PgPool, Postgres, Transaction, query_scalar};
use tokio::time::{Instant, timeout, timeout_at};

use super::error::clean;
use crate::{Error, Kind, Result, store::LOCK_WAIT};

pub const ATTEMPT: Duration = Duration::from_secs(30);
const COMMIT: Duration = Duration::from_secs(10);

// Only journal-owned transactions have a short idle limit.
pub fn begin_sql(lock_ms: u128) -> AssertSqlSafe<String> {
    AssertSqlSafe(format!(
        "BEGIN ISOLATION LEVEL READ COMMITTED;
         SET LOCAL search_path = pg_catalog, pg_temp;
         SET LOCAL lock_timeout = {lock_ms};
         SET LOCAL idle_in_transaction_session_timeout = '30s'"
    ))
}

pub async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>> {
    Ok(pool.begin_with(begin_sql(LOCK_WAIT.as_millis())).await?)
}

pub async fn commit_transaction(tx: Transaction<'_, Postgres>) -> Result<()> {
    timeout(COMMIT, tx.commit()).await??;

    Ok(())
}

pub async fn now(db: &mut PgConnection) -> Result<i64> {
    Ok(
        query_scalar("SELECT (extract(epoch FROM clock_timestamp()) * 1000000000)::bigint")
            .fetch_one(db)
            .await?,
    )
}

pub async fn bounded<T>(end: Instant, work: impl Future<Output = Result<T>>) -> Result<T> {
    timeout_at(end, work)
        .await
        .map_err(|_| Error::from_kind(Kind::Unavailable).context("PostgreSQL journal timed out"))?
        .map_err(clean)
}
