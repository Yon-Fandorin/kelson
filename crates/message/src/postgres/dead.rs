//! Retries or releases one final failure under the same locks as submission.

use sqlx::{PgConnection, Row, postgres::PgRow, query};

use super::{finish, line, lock, transaction::now, validation};
use crate::{CommandId, Error, Rejection, Result, rejection};

async fn target(db: &mut PgConnection, group: &str, id: CommandId) -> Result<PgRow> {
    validation::name(group)?;
    let missing = || rejection::missing(group, id);
    let original =
        query("SELECT topic, version, key, seq FROM kelson_message.messages WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(missing)?;
    let seq: i64 = original.try_get("seq")?;
    let topic = (
        original.try_get("topic")?,
        original.try_get::<i64, _>("version")? as u32,
    );
    lock::topics(db, [topic], true).await?;
    lock::lock(db, original.try_get::<Option<&[u8]>, _>("key")?).await?;

    // Pruning can delete the original while we wait. Read the delivery only after this lock.
    query("SELECT seq FROM kelson_message.messages WHERE seq = $1 FOR UPDATE")
        .bind(seq)
        .execute(&mut *db)
        .await?;
    query(
        "SELECT d.grp, d.seq, d.key, d.ord, d.state, d.attempt, d.expires, m.visible,
                coalesce(d.lease_until > clock_timestamp(), false) AS running,
                EXISTS (SELECT FROM kelson_message.subscriptions s
                        WHERE (s.grp, s.kind, s.topic, s.version) =
                              (d.grp, m.kind, m.topic, m.version)) AS subscribed
         FROM kelson_message.deliveries d JOIN kelson_message.messages m USING (seq)
         WHERE d.grp = (SELECT id FROM kelson_message.groups WHERE name = $1) AND d.seq = $2
         FOR UPDATE OF d",
    )
    .bind(group)
    .bind(seq)
    .fetch_optional(db)
    .await?
    .ok_or_else(missing)
}

pub async fn retry_dead(db: &mut PgConnection, group: &str, id: CommandId) -> Result<()> {
    let job = target(db, group, id).await?;
    let now = now(db).await?;
    let state: &str = job.try_get("state")?;
    let expired = job
        .try_get::<Option<i64>, _>("expires")?
        .is_some_and(|end| end <= now);
    let reason = match state {
        _ if job.try_get("running")? => Some(Rejection::Running),
        "expired" => Some(Rejection::Expired),
        "dead" | "blocked" if expired => Some(Rejection::Expired),
        "dead" | "blocked" if job.try_get::<i64, _>("attempt")? == i64::from(u32::MAX) => {
            Some(Rejection::NoAttemptLeft)
        },
        "dead" | "blocked" if !job.try_get::<bool, _>("subscribed")? => Some(Rejection::NoHandler),
        "dead" | "blocked" => None,
        _ => Some(Rejection::NotDead),
    };

    if let Some(reason) = reason {
        return Err(Error::from_coded(reason));
    }

    let (grp, seq) = (job.try_get("grp")?, job.try_get("seq")?);
    query(
        "UPDATE kelson_message.deliveries SET state = 'pending', finished = NULL, attempt = attempt + 1,
                head = head OR key IS NULL, pinned = true, ready = greatest($3::bigint, $4::bigint)
         WHERE grp = $1 AND seq = $2",
    )
    .bind(grp)
    .bind(seq)
    .bind(now)
    .bind(job.try_get::<Option<i64>, _>("visible")?)
    .execute(&mut *db)
    .await?;

    if state == "dead"
        && let Some(key) = job.try_get::<Option<Vec<u8>>, _>("key")?
        && !line::place(db, &[(grp, key, job.try_get("ord")?, seq)], true).await?
    {
        return Err(Error::from_coded(Rejection::KeyHeld));
    }

    Ok(())
}

pub async fn release_dead(db: &mut PgConnection, group: &str, id: CommandId) -> Result<()> {
    let job = target(db, group, id).await?;
    if job.try_get::<&str, _>("state")? != "blocked" {
        return Err(Error::from_coded(Rejection::NotBlocked));
    }

    let (grp, seq) = (job.try_get("grp")?, job.try_get("seq")?);
    let n = now(db).await?;
    finish::end(db, grp, seq, n, "dead", None).await
}

#[cfg(test)]
mod tests;
