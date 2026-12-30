//! Reads and verifies stored messages and records failures for corrupt originals.

use std::sync::Arc;

use rusqlite::Row;

use super::journal::Journal;
use crate::{
    Error, MessageKind, Meta, Queue, Result,
    journal::{Unreadable, checksum, message_kind, time},
    store::{Entry, ReadyAt},
};

impl Journal {
    pub fn message(
        &self,
        (grp, seq): (i64, i64),
        group: &str,
        topic: Option<&'static str>,
        attempt: u32,
        now: i64,
        unreadable: &mut Vec<Unreadable>,
    ) -> Result<Option<Entry>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT id, kind, source, topic, version, key, correlation_id, causation_id,
             created, appended, visible, expires, crc, body FROM messages WHERE seq = ?",
        )?;
        let mut rows = stmt.query([seq])?;
        let original = rows
            .next()?
            .ok_or_else(|| Error::msg("journal message is missing"))
            .and_then(|row| decode(row, seq, group, topic, attempt));

        match original {
            Ok(message) => Ok(Some(message)),
            Err(error) => {
                self.fail(grp, seq, now, &error, false)?;
                unreadable.push(Unreadable::new(group, seq, &error));

                Ok(None)
            },
        }
    }
}

fn decode(
    r: &Row<'_>,
    seq: i64,
    group: &str,
    topic: Option<&'static str>,
    attempt: u32,
) -> Result<Entry> {
    let created = r.get(8)?;
    let visible: Option<i64> = r.get(10)?;
    let expires: Option<i64> = r.get(11)?;
    let name = r.get_ref(3)?.as_str()?;
    let topic = match topic {
        Some(topic) if topic == name => topic,
        Some(_) => return Err(Error::msg("journal delivery topic mismatch")),
        // Unrequested expirations use the stored name for the checksum and the log only.
        None => "",
    };

    let kind = message_kind(r.get_ref(1)?.as_str()?)?;
    let message = Entry {
        meta: Meta {
            id: r.get(0)?,
            source: r.get(2)?,
            topic,
            version: r.get(4)?,
            key: r.get(5)?,
            seq: Some(seq.try_into()?),
            time: time(created),
            correlation_id: r.get(6)?,
            causation_id: r.get(7)?,
            attempt,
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
        body: Arc::from(r.get_ref(13)?.as_blob()?),
    };

    if checksum(&message, name, created, r.get(9)?, visible, expires) != r.get::<_, u32>(12)? {
        return Err(Error::msg(format!(
            "journal checksum mismatch at sequence {seq}"
        )));
    }

    Ok(message)
}
