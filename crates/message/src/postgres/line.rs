//! Maintains one delivery head per group and ordering key.

use sqlx::{PgConnection, postgres::PgBindIterExt, query};

use crate::Result;

// Every caller just inserted the candidates or reopened them. Filtering on finished
// here can make PostgreSQL scan the candidate array once per unfinished delivery.
const PLACE: &str = "UPDATE kelson_message.deliveries d SET head = true, pinned = $4
         FROM unnest($1::bigint[], $2::bytea[], $3::bigint[]) c(grp, key, seq)
         WHERE d.grp = c.grp AND d.seq = c.seq AND d.key = c.key
           AND NOT EXISTS (
               SELECT 1 FROM kelson_message.deliveries
               WHERE grp = c.grp AND key = c.key AND head)";

// Each group and key contributes only its earliest new candidate. A claim can pin the
// old head while the first UPDATE waits, so test for a surviving head in a new statement.
pub async fn place(
    db: &mut PgConnection,
    candidates: &[(i64, Vec<u8>, i64, i64)],
    manual: bool,
) -> Result<bool> {
    if candidates.is_empty() {
        return Ok(false);
    }

    query(
        "UPDATE kelson_message.deliveries d SET head = false
         FROM unnest($1::bigint[], $2::bytea[], $3::bigint[], $4::bigint[]) c(grp, key, ord, seq)
         WHERE d.grp = c.grp AND d.key = c.key AND d.head AND NOT d.pinned
           AND ($5 OR (d.ord, d.seq) > (c.ord, c.seq))",
    )
    .bind(candidates.iter().map(|c| c.0).bind_iter())
    .bind(candidates.iter().map(|c| &c.1).bind_iter())
    .bind(candidates.iter().map(|c| c.2).bind_iter())
    .bind(candidates.iter().map(|c| c.3).bind_iter())
    .bind(manual)
    .execute(&mut *db)
    .await?;

    let result = query(PLACE)
        .bind(candidates.iter().map(|c| c.0).bind_iter())
        .bind(candidates.iter().map(|c| &c.1).bind_iter())
        .bind(candidates.iter().map(|c| c.3).bind_iter())
        .bind(manual)
        .execute(db)
        .await?;

    Ok(result.rows_affected() != 0)
}

pub async fn promote(db: &mut PgConnection, grp: i64, key: &[u8]) -> Result<()> {
    query(
        "UPDATE kelson_message.deliveries SET head = true WHERE grp = $1 AND seq = (
             SELECT seq FROM kelson_message.deliveries WHERE grp = $1 AND key = $2
             AND finished IS NULL ORDER BY ord, seq LIMIT 1)
         AND NOT EXISTS (SELECT 1 FROM kelson_message.deliveries WHERE grp = $1 AND key = $2 AND head)",
    )
    .bind(grp)
    .bind(key)
    .execute(db)
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests;
