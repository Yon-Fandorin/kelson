//! Writes messages in a transaction that the application commits.

use sqlx::{Acquire, Postgres, Transaction, query, query_as};
use tokio::time::Instant;

use super::{
    attached::Attached,
    error::{IGNORED_SQL_ERROR, clean, refused, state},
    schema::header,
    store::Database,
    submit,
};
use crate::{
    Error, Kind, Result,
    store::{Entry, LOCK_WAIT},
};

// The outer commit belongs to the caller. Only the worker's poll can observe it.
pub async fn write_in(
    journal: &Attached,
    started: Instant,
    tx: &mut Transaction<'_, Postgres>,
    messages: Vec<Entry>,
) -> Result<()> {
    submit_in(&journal.store, tx, &messages, started + LOCK_WAIT)
        .await
        .map_err(|error| match state(&error) {
            Some("40P01") => Error::from_kind(Kind::Unavailable)
                .context("deadlock (SQLSTATE 40P01), roll back and retry the whole transaction"),
            Some("25P02") => refused(IGNORED_SQL_ERROR),
            _ => clean(error),
        })
}

// Dropping a pending query leaves the caller's connection waiting for its reply.
async fn submit_in(
    store: &Database,
    tx: &mut Transaction<'_, Postgres>,
    messages: &[Entry],
    deadline: Instant,
) -> Result<()> {
    let mut point = tx.begin().await?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.as_millis() == 0 {
        return Err(Error::from_kind(Kind::Unavailable).context("journal admission timed out"));
    }

    let (isolation, path, wait): (String, String, String) = query_as(
        "WITH saved AS MATERIALIZED (
             SELECT pg_catalog.current_setting('search_path') AS path,
                    pg_catalog.current_setting('lock_timeout') AS wait)
         SELECT pg_catalog.current_setting('transaction_isolation'), path, wait,
                pg_catalog.set_config('search_path', 'pg_catalog, pg_temp', true),
                pg_catalog.set_config('lock_timeout', CASE
                    WHEN wait::pg_catalog.interval OPERATOR(pg_catalog.>) '0'
                     AND wait::pg_catalog.interval OPERATOR(pg_catalog.<) $1::pg_catalog.text::pg_catalog.interval
                    THEN wait ELSE $1 END, true)
         FROM saved",
    )
    .bind(format!("{}ms", remaining.as_millis()))
    .fetch_one(&mut *point)
    .await?;

    if isolation != "read committed" {
        return Err(refused("journal writes require READ COMMITTED"));
    }

    if header(&mut point).await?.0 != store.id {
        return Err(refused("use a transaction on the same journal"));
    }

    submit::lock(&mut point, messages, None).await?;
    submit::append_locked(&mut point, messages).await?;

    query("SELECT set_config('search_path', $1, true), set_config('lock_timeout', $2, true)")
        .bind(path)
        .bind(wait)
        .execute(&mut *point)
        .await?;

    point.commit().await?;

    Ok(())
}

#[cfg(test)]
mod tests;
