//! Checks the transaction ID and message on a fresh connection after a lost commit reply.

use std::time::Duration;

use sqlx::{Connection, PgConnection, PgPool, query_scalar};
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;

use super::{
    error::{diagnostic, refused, state, transient},
    transaction::{ATTEMPT, begin_sql},
    warning::warning_due,
};
use crate::{Error, Kind, Result, store::LOCK_WAIT};

pub async fn committed<'a>(
    pool: impl Fn() -> &'a PgPool,
    xid: &str,
    id: Option<Uuid>,
) -> Result<bool> {
    let mut warn = Instant::now();
    let mut delay = 50;
    loop {
        let pool = pool();
        let mut conn = None;
        let probe = async {
            let db = conn.insert(pool.acquire().await?);
            let mut tx = db.begin_with(begin_sql(LOCK_WAIT.as_millis())).await?;

            status(&mut tx, xid, id).await
        };

        let result = timeout(ATTEMPT, probe)
            .await
            .unwrap_or_else(|e| Err(e.into()));
        let code = match &result {
            Ok(Some(done)) => return Ok(*done),
            Ok(None) => None,
            Err(e) if !pool.is_closed() && (transient(e) || e.kind() == Kind::Unavailable) => {
                if state(e) != Some("55P03")
                    && let Some(db) = conn.take()
                {
                    drop(db.detach());
                }

                state(e)
            },
            Err(e) => {
                return Err(refused(diagnostic(
                    "cannot confirm PostgreSQL commit, check the primary before retrying",
                    state(e),
                )));
            },
        };

        drop(conn);
        if warning_due(&mut warn) {
            tracing::warn!(
                target: "kelson_message::postgres::transaction",
                sqlstate = code,
                "waiting to confirm journal commit"
            );
        }

        sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(500);
    }
}

async fn status(db: &mut PgConnection, xid: &str, message: Option<Uuid>) -> Result<Option<bool>> {
    // Only a primary can rule out a commit. A recovered primary can see the XID as future.
    let status = query_scalar::<_, Option<String>>(
        "SELECT CASE WHEN pg_is_in_recovery() THEN 'recovery'
                     ELSE pg_xact_status($1::text::xid8) END",
    )
    .bind(xid)
    .fetch_one(&mut *db)
    .await
    .map_err(Error::from);
    if status.as_ref().is_err_and(|e| state(e) == Some("22023")) {
        return Ok(Some(false));
    }

    match (status?.as_deref(), message) {
        // Crash recovery can reuse an XID. Take a fresh snapshot after checking it.
        (Some("committed"), Some(id)) => Ok(Some(
            query_scalar("SELECT EXISTS (SELECT FROM kelson_message.messages WHERE id = $1)")
                .bind(id)
                .fetch_one(db)
                .await?,
        )),
        (Some("committed"), None) => Ok(Some(true)),
        (Some("aborted"), _) => Ok(Some(false)),
        (Some("in progress"), _) => Ok(None),
        (Some("recovery"), _) => Err(Error::from_kind(Kind::Unavailable)),
        _ => Err(refused("unknown transaction status")),
    }
}

#[cfg(test)]
mod tests;
