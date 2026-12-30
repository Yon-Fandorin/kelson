//! Appends immutable originals and resolves their recipients inside the writer transaction.

use rusqlite::{OptionalExtension, params};

use super::{error::refused, journal::Journal};
use crate::{
    Error, Kind, MessageKind, Meta, Result,
    journal::{checksum, stored_kind, timestamp, validate},
    store::{Entry, Stored},
};

impl Journal {
    pub fn append(&self, messages: &[Entry]) -> Result<Vec<Stored>> {
        if messages.is_empty() {
            return Ok(vec![]);
        }

        validate(messages)?;
        let appended: i64 = self
            .db
            .prepare_cached("UPDATE journal SET appended = max(appended, ?) RETURNING appended")?
            .query_row([self.now()?], |r| r.get(0))?;

        messages
            .iter()
            .map(|message| self.insert(message, appended))
            .collect()
    }

    fn insert(&self, message: &Entry, appended: i64) -> Result<Stored> {
        let meta = &message.meta;
        let groups = self.recipients(message)?;
        let kind = stored_kind(message.kind)?;
        let created = timestamp(meta.time)?;
        let visible = message.visible_at.map(|t| timestamp(t.wall)).transpose()?;
        let expires = message.expires_at.map(timestamp).transpose()?;

        let mut insert = self.db.prepare_cached(
            "INSERT INTO messages(id, kind, source, topic, version, key, correlation_id,
                causation_id, created, appended, visible, expires, crc, body)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO NOTHING RETURNING seq",
        )?;
        let values = params![
            meta.id,
            kind,
            meta.source,
            meta.topic,
            meta.version,
            meta.key,
            meta.correlation_id,
            meta.causation_id,
            created,
            appended,
            visible,
            expires,
            checksum(message, meta.topic, created, appended, visible, expires),
            &*message.body,
        ];
        let seq: i64 = insert
            .query_row(values, |r| r.get(0))
            .optional()?
            .ok_or_else(|| {
                Error::from_kind(Kind::AlreadyExists).context("duplicate journal message ID")
            })?;

        for (grp, ordered) in groups {
            self.enqueue(grp, seq, ordered)?;
        }

        Ok(Stored {
            id: meta.id,
            seq: seq.try_into()?,
        })
    }

    fn recipients(&self, message: &Entry) -> Result<Vec<(i64, bool)>> {
        let Meta { topic, version, .. } = message.meta;
        if let Some(group) = &message.target {
            let grp = self
                .lookup(group, topic, version, MessageKind::Command)?
                .ok_or_else(|| refused("no subscription for command"))?;

            return Ok(vec![grp]);
        }

        let groups = self
            .db
            .prepare_cached(
                "SELECT grp, ordered FROM subscriptions WHERE topic = ? AND version = ? AND kind = 'event'",
            )?
            .query_map(params![topic, version], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;

        if !self.warned.borrow().contains(&(topic, version))
            && self.db.prepare_cached(
                "SELECT 1 FROM subscriptions s WHERE topic = ?1 AND version != ?2 AND kind = 'event'
                 AND NOT EXISTS (SELECT 1 FROM subscriptions WHERE topic = ?1 AND version = ?2
                                 AND grp = s.grp AND kind = 'event') LIMIT 1",
            )?.exists(params![topic, version])?
        {
            self.warned.borrow_mut().insert((topic, version));
            tracing::warn!(
                target: "kelson_message::sqlite::messages",
                topic,
                version,
                "some subscribers only handle other versions"
            );
        }

        Ok(groups)
    }
}
