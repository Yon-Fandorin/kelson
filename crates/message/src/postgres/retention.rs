//! Coordinates one page of retention work at a time across servers.

use sqlx::{PgConnection, query, query_as};
use tokio::task::yield_now;

use super::{
    store::Database,
    transaction::now,
    write::{Policy, write},
};
use crate::{Result, Retention, journal::cutoffs};

// The scan and the post-lock check must use the same retention rule.
macro_rules! expired {
    () => {
        "(SELECT CASE WHEN bool_or(state <> 'discarded')
                      THEN bool_and(finished IS NOT NULL AND
                                    finished <= CASE state WHEN 'dead' THEN $2::bigint ELSE $1::bigint END)
                      ELSE greatest(m.appended, m.visible) <= $1 END
          FROM kelson_message.deliveries d WHERE d.seq = m.seq)"
    };
}

// Advance past every original examined, including retained and busy rows.
const PAGE: &str = concat!(
    "WITH owner AS (SELECT swept FROM kelson_message.journal FOR UPDATE SKIP LOCKED),
     page AS MATERIALIZED (
         SELECT m.seq, ",
    expired!(),
    " AS expired FROM kelson_message.messages m
         WHERE m.seq > (SELECT swept FROM owner) ORDER BY m.seq LIMIT 1000
     )
     UPDATE kelson_message.journal
     SET swept = CASE WHEN EXISTS (SELECT FROM kelson_message.messages WHERE seq > last.seq)
                      THEN last.seq ELSE 0 END
     FROM (SELECT max(seq) AS seq FROM page) last
     WHERE EXISTS (SELECT FROM owner)
     RETURNING swept <> 0, ARRAY(
         SELECT seq FROM kelson_message.messages
         WHERE seq = ANY(ARRAY(SELECT seq FROM page WHERE expired))
         ORDER BY seq FOR UPDATE SKIP LOCKED
     )"
);
const DELETE: &str = concat!(
    "DELETE FROM kelson_message.messages m WHERE seq = ANY($3) AND ",
    expired!()
);

pub async fn prune(store: &Database, retention: Retention) -> Result<()> {
    loop {
        let (removed, more) =
            write(|| store.worker(), Policy::Worker(None), &retention, sweep).await?;
        tracing::debug!(removed, "pruned journal originals");
        if !more {
            return Ok(());
        }

        yield_now().await;
    }
}

async fn sweep(db: &mut PgConnection, retention: &Retention) -> Result<(u64, bool)> {
    let (completed, failed) = cutoffs(retention, now(db).await?);
    let Some((more, locked)) = query_as::<_, (bool, Vec<i64>)>(PAGE)
        .bind(completed)
        .bind(failed)
        .fetch_optional(&mut *db)
        .await?
    else {
        return Ok((0, false));
    };

    if locked.is_empty() {
        return Ok((0, more));
    }

    // Take a new snapshot after locking so committed retries and replays count.
    let removed = query(DELETE)
        .bind(completed)
        .bind(failed)
        .bind(locked)
        .execute(db)
        .await?;

    Ok((removed.rows_affected(), more))
}

#[cfg(test)]
mod tests;
