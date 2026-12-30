//! Inserts immutable messages and their deliveries in the caller's transaction.

use std::collections::HashMap;

use sqlx::{PgConnection, postgres::PgBindIterExt, query_as, query_scalar};
use uuid::Uuid;

use super::{line, transaction::now};
use crate::{
    Error, Kind, Result,
    journal::{checksum, stored_kind, timestamp},
    store::{Entry, Stored},
};

pub fn key(m: &Entry) -> Option<&[u8]> {
    m.meta.key.as_deref().map(str::as_bytes)
}

pub async fn insert(
    db: &mut PgConnection,
    messages: &[Entry],
    groups: &[Option<String>],
) -> Result<Vec<Stored>> {
    let kinds = messages
        .iter()
        .map(|m| stored_kind(m.kind))
        .collect::<Result<Vec<_>>>()?;
    let now = now(db).await?;
    let previous = if messages.iter().any(|m| key(m).is_some()) {
        query_scalar(
            "SELECT coalesce((SELECT appended FROM kelson_message.messages
                              WHERE key = k ORDER BY appended DESC LIMIT 1), 0)
             FROM unnest($1::bytea[]) WITH ORDINALITY i(k, pos) ORDER BY pos",
        )
        .bind(messages.iter().map(key).bind_iter())
        .fetch_all(&mut *db)
        .await?
    } else {
        vec![now; messages.len()]
    };

    let mut times = Vec::with_capacity(messages.len());
    for (m, last) in messages.iter().zip(previous) {
        let created = timestamp(m.meta.time)?;
        let appended = now.max(last);
        let visible = m.visible_at.map(|at| timestamp(at.wall)).transpose()?;
        let expires = m.expires_at.map(timestamp).transpose()?;
        let crc = checksum(m, m.meta.topic, created, appended, visible, expires);
        times.push((created, appended, visible, expires, i64::from(crc)));
    }

    let inserted: Vec<(Uuid, i64)> = query_as(
        "INSERT INTO kelson_message.messages(id, kind, source, topic, version, key, correlation_id,
             causation_id, created, appended, visible, expires, crc, body)
         SELECT id, kind, source, topic, version, key, corr, cause, created, appended, visible, expires, crc, body
         FROM unnest($1::uuid[], $2::text[], $3::text[], $4::text[], $5::bigint[], $6::bytea[],
              $7::uuid[], $8::uuid[], $9::bigint[], $10::bigint[], $11::bigint[], $12::bigint[],
              $13::bigint[], $14::bytea[]) WITH ORDINALITY
              i(id,kind,source,topic,version,key,corr,cause,created,appended,visible,expires,crc,body,pos)
         ORDER BY pos ON CONFLICT(id) DO NOTHING RETURNING id, seq",
    )
    .bind(messages.iter().map(|m| m.meta.id).bind_iter())
    .bind(kinds)
    .bind(messages.iter().map(|m| m.meta.source.as_str()).bind_iter())
    .bind(messages.iter().map(|m| m.meta.topic).bind_iter())
    .bind(messages.iter().map(|m| i64::from(m.meta.version)).bind_iter())
    .bind(messages.iter().map(key).bind_iter())
    .bind(messages.iter().map(|m| m.meta.correlation_id).bind_iter())
    .bind(messages.iter().map(|m| m.meta.causation_id).bind_iter())
    .bind(times.iter().map(|t| t.0).bind_iter())
    .bind(times.iter().map(|t| t.1).bind_iter())
    .bind(times.iter().map(|t| t.2).bind_iter())
    .bind(times.iter().map(|t| t.3).bind_iter())
    .bind(times.iter().map(|t| t.4).bind_iter())
    .bind(messages.iter().map(|m| &*m.body).bind_iter())
    .fetch_all(&mut *db)
    .await?;

    let mut by_id: HashMap<_, _> = inserted.into_iter().collect();
    let mut receipts = Vec::with_capacity(messages.len());
    for m in messages {
        let id = m.meta.id;
        let seq = by_id.remove(&id).ok_or_else(|| {
            Error::from_kind(Kind::AlreadyExists).context("duplicate journal message ID")
        })?;

        receipts.push(Stored {
            id,
            seq: seq.try_into()?,
        });
    }

    deliver(db, &receipts, groups, now).await?;

    Ok(receipts)
}

async fn deliver(
    db: &mut PgConnection,
    receipts: &[Stored],
    groups: &[Option<String>],
    now: i64,
) -> Result<()> {
    // Keep head, ord and ready consistent with subscription::replay.
    let heads = query_as(
        "WITH added AS (
             INSERT INTO kelson_message.deliveries(grp, seq, kind, topic, version, key, head, ord, ready, expires)
             SELECT s.grp, m.seq, m.kind, m.topic, m.version, CASE WHEN s.ordered THEN m.key END,
                    NOT s.ordered OR m.key IS NULL, greatest(m.appended, m.visible),
                    coalesce(m.visible, least(m.appended, $3)), m.expires
             FROM unnest($1::bigint[], $2::text[]) i(seq, target)
             JOIN kelson_message.messages m USING(seq)
             JOIN kelson_message.subscriptions s USING(topic, version, kind)
             JOIN kelson_message.groups g ON g.id = s.grp
             WHERE i.target IS NULL OR i.target = g.name
             RETURNING grp, key, ord, seq)
         SELECT DISTINCT ON (grp, key) grp, key, ord, seq FROM added
         WHERE key IS NOT NULL ORDER BY grp, key, ord, seq",
    )
    .bind(receipts.iter().map(|r| r.seq as i64).bind_iter())
    .bind(groups)
    .bind(now)
    .fetch_all(&mut *db)
    .await?;
    line::place(db, &heads, false).await?;

    Ok(())
}

#[cfg(test)]
mod tests;
