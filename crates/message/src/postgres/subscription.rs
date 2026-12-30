//! Lists subscriptions and changes deliveries under the same topic and key locks as submission.

use sqlx::{PgConnection, Row, postgres::PgRow, query, query_as, query_scalar};

use super::{error::refused, line, lock, transaction::now, validation};
use crate::{
    Error, Kind, MessageKind, Rejection, Replay, Result, Subscription, SubscriptionInfo,
    journal::{message_kind, range, stored_kind, time},
};

const SUBSCRIPTIONS: &str =
    "SELECT g.name, s.topic, s.version, s.kind, s.seen, count(d.seq) AS pending, min(m.appended) AS oldest
     FROM kelson_message.subscriptions s JOIN kelson_message.groups g ON g.id = s.grp
     LEFT JOIN kelson_message.deliveries d
       ON (d.grp, d.kind, d.topic, d.version) = (s.grp, s.kind, s.topic, s.version)
       AND d.finished IS NULL
     LEFT JOIN kelson_message.messages m ON m.seq = d.seq
     GROUP BY g.name, s.grp, s.topic, s.version ORDER BY g.name, s.topic, s.version";

pub async fn subscriptions(db: &mut PgConnection) -> Result<Vec<(SubscriptionInfo, MessageKind)>> {
    query(SUBSCRIPTIONS)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|row| {
            Ok((
                SubscriptionInfo {
                    subscription: Subscription {
                        group: row.try_get("name")?,
                        topic: row.try_get("topic")?,
                        version: row.try_get::<i64, _>("version")? as u32,
                    },
                    pending: row.try_get::<i64, _>("pending")? as u64,
                    oldest: row.try_get::<Option<i64>, _>("oldest")?.map(time),
                    seen: time(row.try_get("seen")?),
                },
                message_kind(row.try_get("kind")?)?,
            ))
        })
        .collect()
}

async fn subscriber(
    db: &mut PgConnection,
    sub: &Subscription,
    shared: bool,
) -> Result<(i64, bool, MessageKind)> {
    validation::name(&sub.group)?;
    validation::name(&sub.topic)?;
    lock::topics(db, [(sub.topic.as_str(), sub.version)], shared).await?;
    let (grp, ordered, kind): (i64, bool, String) = query_as(
        "SELECT grp, ordered, kind FROM kelson_message.subscriptions
         WHERE grp = (SELECT id FROM kelson_message.groups WHERE name = $1)
           AND topic = $2 AND version = $3",
    )
    .bind(&sub.group)
    .bind(&sub.topic)
    .bind(i64::from(sub.version))
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::from_kind(Kind::NotFound).context("no such subscription"))?;

    Ok((grp, ordered, message_kind(&kind)?))
}

const EVENTS: &str = "SELECT m.seq, CASE WHEN $5 THEN m.key END
     FROM kelson_message.messages m LEFT JOIN kelson_message.deliveries d ON d.grp = $6 AND d.seq = m.seq
     WHERE m.kind = 'event' AND m.topic = $1 AND m.version = $2 AND m.seq BETWEEN $3 AND $4
       AND (d.seq IS NULL OR d.state = 'discarded' OR ($7 AND d.finished IS NOT NULL))
     ORDER BY m.seq";

pub async fn replay(db: &mut PgConnection, sub: &Subscription, request: &Replay) -> Result<usize> {
    let (grp, ordered, kind) = subscriber(db, sub, true).await?;
    if kind != MessageKind::Event {
        return Err(refused("only event subscriptions can replay events"));
    }

    let (start, end, finished) = range(request);
    if start > end {
        return Ok(0);
    }

    let events: Vec<(i64, Option<Vec<u8>>)> = query_as(EVENTS)
        .bind(&sub.topic)
        .bind(i64::from(sub.version))
        .bind(start as i64)
        .bind(end as i64)
        .bind(ordered)
        .bind(grp)
        .bind(finished)
        .fetch_all(&mut *db)
        .await?;
    if events.is_empty() {
        return Ok(0);
    }

    lock::lock(db, events.iter().filter_map(|(_, key)| key.as_deref())).await?;
    // A late commit in the range may have a key that we did not lock.
    let originals: Vec<i64> = query_scalar(
        "SELECT seq FROM kelson_message.messages WHERE seq = ANY($1) ORDER BY seq FOR UPDATE",
    )
    .bind(events.iter().map(|e| e.0).collect::<Vec<_>>())
    .fetch_all(&mut *db)
    .await?;

    // Keep head, ord and ready consistent with append::deliver.
    let mut queued: Vec<(i64, Option<Vec<u8>>, i64, i64)> = query_as(
        "WITH queued AS (
             INSERT INTO kelson_message.deliveries
                 (grp, seq, kind, topic, version, key, head, ord, ready, expires)
             SELECT $1, seq, kind, topic, version, CASE WHEN $3 THEN key END, NOT $3 OR key IS NULL,
                    greatest(appended, visible), coalesce(visible, least(appended, $4)), expires
             FROM kelson_message.messages WHERE seq = ANY($2) ORDER BY seq
             ON CONFLICT (grp, seq) DO UPDATE SET
                 state = 'pending', finished = NULL, attempt = 1, stops = 0,
                 key = excluded.key, head = excluded.head, pinned = false, ready = excluded.ready
             WHERE deliveries.state = 'discarded' OR ($5 AND deliveries.finished IS NOT NULL)
             RETURNING grp, key, ord, seq
         ), cleared AS (
             DELETE FROM kelson_message.failures WHERE grp = $1 AND seq IN (SELECT seq FROM queued)
         )
         SELECT grp, key, ord, seq FROM queued ORDER BY key, ord, seq",
    )
    .bind(grp)
    .bind(originals)
    .bind(ordered)
    .bind(now(db).await?)
    .bind(finished)
    .fetch_all(&mut *db)
    .await?;

    let count = queued.len();
    // Unordered deliveries are already heads. Only the first candidate for each key can win.
    queued.dedup_by(|a, b| a.1 == b.1);
    let heads: Vec<_> = queued
        .into_iter()
        .filter_map(|(grp, key, ord, seq)| Some((grp, key?, ord, seq)))
        .collect();
    line::place(db, &heads, false).await?;

    Ok(count)
}

pub async fn remove(
    db: &mut PgConnection,
    sub: &Subscription,
    active: Option<MessageKind>,
) -> Result<usize> {
    let (grp, _, kind) = subscriber(db, sub, false).await?;
    if active == Some(kind) {
        return Err(refused("remove the handler first"));
    }

    let kind = stored_kind(kind)?;
    let route = |sql| {
        query(sql)
            .bind(grp)
            .bind(&sub.topic)
            .bind(i64::from(sub.version))
            .bind(kind)
    };

    let keys: Vec<Vec<u8>> = route(
        "SELECT DISTINCT key FROM kelson_message.deliveries
         WHERE grp = $1 AND topic = $2 AND version = $3 AND kind = $4 AND finished IS NULL AND key IS NOT NULL",
    )
    .try_map(|row: PgRow| row.try_get(0))
    .fetch_all(&mut *db)
    .await?;
    lock::lock(db, keys.iter().map(Vec::as_slice)).await?;

    // Lock even the idle deliveries so that no worker can claim one after this check.
    let running: bool = route(
        "SELECT coalesce(bool_or(lease_until > clock_timestamp()), false) FROM (
             SELECT lease_until FROM kelson_message.deliveries
             WHERE grp = $1 AND topic = $2 AND version = $3 AND kind = $4 AND finished IS NULL
             ORDER BY seq FOR UPDATE
         ) pending",
    )
    .fetch_one(&mut *db)
    .await?
    .try_get(0)?;
    if running {
        return Err(Error::from_coded(Rejection::Running));
    }

    let changed = route(
        "WITH removed AS (
             DELETE FROM kelson_message.subscriptions WHERE grp = $1 AND topic = $2 AND version = $3
         )
         UPDATE kelson_message.deliveries SET state = 'discarded', finished = $5, head = false,
                pinned = false, lease_until = NULL, cancel = false, stops = 0
         WHERE grp = $1 AND topic = $2 AND version = $3 AND kind = $4 AND finished IS NULL",
    )
    .bind(now(db).await?)
    .execute(&mut *db)
    .await?;

    query(
        "UPDATE kelson_message.deliveries d SET head = true
         FROM unnest($2::bytea[]) k(key), LATERAL (
             SELECT seq FROM kelson_message.deliveries
             WHERE grp = $1 AND key = k.key AND finished IS NULL ORDER BY ord, seq LIMIT 1
         ) n WHERE d.grp = $1 AND d.seq = n.seq
           AND NOT EXISTS (SELECT FROM kelson_message.deliveries WHERE grp = $1 AND key = k.key AND head)",
    )
    .bind(grp)
    .bind(keys)
    .execute(db)
    .await?;

    Ok(changed.rows_affected() as usize)
}

#[cfg(test)]
mod tests;
