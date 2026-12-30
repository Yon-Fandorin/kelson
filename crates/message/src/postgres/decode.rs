//! Restores an original message from a delivery row and checks its route and checksum.

use std::sync::Arc;

use sqlx::{Row, postgres::PgRow};

use crate::{
    Error, MessageKind, Meta, Queue, Result,
    journal::{checksum, message_kind, time},
    store::{Entry, ReadyAt, Slots},
};

pub fn decode(row: &PgRow, group: &str, slot: Option<&Slots>) -> Result<Entry> {
    let name: &str = row.try_get("topic")?;
    let created = row.try_get("created")?;
    let visible: Option<i64> = row.try_get("visible")?;
    let expires: Option<i64> = row.try_get("expires")?;
    let seq: i64 = row.try_get("seq")?;
    let version = row.try_get::<i64, _>("version")?.try_into()?;
    let kind = message_kind(row.try_get("kind")?)?;
    if slot.is_some_and(|s| s.kind != kind || !s.matches(group, name, version)) {
        return Err(Error::msg("journal delivery route mismatch"));
    }

    let message = Entry {
        meta: Meta {
            id: row.try_get("id")?,
            source: row.try_get("source")?,
            topic: slot.map_or("", |s| s.topic),
            version,
            key: row
                .try_get::<Option<Vec<u8>>, _>("key")?
                .map(String::from_utf8)
                .transpose()
                .map_err(|_| Error::msg("invalid journal key"))?,
            seq: Some(seq.try_into()?),
            time: time(created),
            correlation_id: row.try_get("correlation_id")?,
            causation_id: row.try_get("causation_id")?,
            attempt: row.try_get::<i64, _>("attempt")?.try_into()?,
        },
        kind,
        message_type: None,
        queue: Some(Queue::Journal),
        history: None,
        target: (kind == MessageKind::Command).then(|| group.to_owned()),
        visible_at: visible.map(|ns| ReadyAt {
            wall: time(ns),
            monotonic: None,
        }),
        expires_at: expires.map(time),
        body: Arc::from(row.try_get::<&[u8], _>("body")?),
    };

    let crc = checksum(
        &message,
        name,
        created,
        row.try_get("appended")?,
        visible,
        expires,
    );
    if i64::from(crc) != row.try_get::<i64, _>("crc")? {
        return Err(Error::msg(format!(
            "journal checksum mismatch at sequence {seq}"
        )));
    }

    Ok(message)
}
