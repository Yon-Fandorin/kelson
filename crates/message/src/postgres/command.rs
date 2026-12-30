//! Looks up and cancels one command by its ID.

use sqlx::{PgConnection, Row, query, query_as};

use super::{finish, lock, transaction::now};
use crate::{CancelDecision, CommandId, Error, Result, Status, journal::delivery_status};

pub async fn status(db: &mut PgConnection, id: CommandId) -> Result<Option<Status>> {
    let row: Option<(String, bool)> = query_as(
        "SELECT d.state,coalesce(d.lease_until > clock_timestamp(), false)
         FROM kelson_message.messages m JOIN kelson_message.deliveries d USING(seq)
         WHERE m.id=$1 AND m.kind='command'",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some((state, running)) = row else {
        return Ok(None);
    };

    delivery_status(&state, running)
        .map(Some)
        .ok_or_else(|| Error::msg("unknown journal delivery state"))
}

pub async fn cancel(db: &mut PgConnection, id: CommandId) -> Result<Option<CancelDecision>> {
    let row: Option<(i64, i64, Option<Vec<u8>>)> = query_as(
        "SELECT d.grp,d.seq,d.key FROM kelson_message.messages m
         JOIN kelson_message.deliveries d USING(seq)
         WHERE m.id=$1 AND m.kind='command'",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    let Some((grp, seq, key)) = row else {
        return Ok(None);
    };

    lock::lock(db, key.as_deref()).await?;

    let Some(row) = query(
        "SELECT state, finished IS NOT NULL AS done, cancel, expires,
                lease_until > clock_timestamp() AS running
         FROM kelson_message.deliveries WHERE grp=$1 AND seq=$2 FOR UPDATE",
    )
    .bind(grp)
    .bind(seq)
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(None);
    };

    let state: &str = row.try_get("state")?;
    let requested: bool = row.try_get("cancel")?;

    let decision = if state == "cancelled" {
        CancelDecision::Cancelled
    } else if state == "blocked" || row.try_get("done")? {
        CancelDecision::TooLate
    } else if row.try_get::<Option<bool>, _>("running")? == Some(true) {
        if requested {
            CancelDecision::AlreadyRequested
        } else {
            query("UPDATE kelson_message.deliveries SET cancel=true WHERE grp=$1 AND seq=$2")
                .bind(grp)
                .bind(seq)
                .execute(&mut *db)
                .await?;
            CancelDecision::Requested
        }
    } else {
        let n = now(db).await?;
        let expires: Option<i64> = row.try_get("expires")?;
        if !requested && expires.is_some_and(|at| at <= n) {
            finish::end(db, grp, seq, n, "expired", None).await?;
            CancelDecision::TooLate
        } else {
            finish::end(db, grp, seq, n, "cancelled", None).await?;
            CancelDecision::Cancelled
        }
    };

    Ok(Some(decision))
}
