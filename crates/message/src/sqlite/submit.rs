//! Accepts a submission once its key, limit and the free space allow it.

use std::sync::atomic::Ordering::Relaxed;

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::{error::unavailable, journal::Journal};
use crate::{
    Error, Kind, Result,
    store::{Accepted, Entry, SubmissionKey, Submit},
};

impl Journal {
    pub fn submit(&self, request: &Submit) -> Result<Accepted> {
        let (messages, once, max_outstanding) = match request {
            Submit::New {
                messages,
                once,
                max_outstanding,
            } => (messages, once, max_outstanding),
            Submit::FollowUp(messages) => return self.append(messages).map(Accepted::Inserted),
        };

        if once.is_some() || max_outstanding.is_some() {
            let [
                Entry {
                    target: Some(group),
                    ..
                },
            ] = messages.as_slice()
            else {
                return Err(Error::from_kind(Kind::InvalidArgument).context("expected one command"));
            };

            if let Some(key) = once
                && let Some(id) = self.existing(key)?
            {
                return Ok(Accepted::Existing(id));
            }

            if let Some(limit) = max_outstanding
                && let Ok(offset) = i64::try_from(limit.get() - 1)
                && self.db.prepare_cached(
                    "SELECT 1 FROM deliveries d INDEXED BY unfinished JOIN messages m USING(seq)
                     WHERE grp = (SELECT id FROM groups WHERE name = ?)
                       AND finished IS NULL AND kind = 'command' LIMIT 1 OFFSET ?",
                )?.exists(params![group, offset])?
            {
                return Err(unavailable("outstanding command limit reached"));
            }
        }

        if self.low_space.load(Relaxed) {
            return Err(unavailable("journal disk space is low"));
        }

        let stored = self.append(messages)?;
        if let (Some(key), [item]) = (once, stored.as_slice()) {
            self.db
                .prepare_cached(
                    "INSERT INTO submissions(seq, scope, key, fingerprint) VALUES (?, ?, ?, ?)",
                )?
                .execute(params![
                    i64::try_from(item.seq)?,
                    key.scope,
                    key.key,
                    key.fingerprint
                ])?;
        }

        Ok(Accepted::Inserted(stored))
    }

    fn existing(&self, key: &SubmissionKey) -> Result<Option<Uuid>> {
        let saved: Option<(Uuid, Option<Vec<u8>>)> = self
            .db
            .prepare_cached(
                "SELECT id, fingerprint FROM submissions JOIN messages USING(seq)
                 WHERE scope = ? AND submissions.key = ?",
            )?
            .query_row(params![key.scope, key.key], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;

        match saved {
            None => Ok(None),
            Some((id, value)) if value == key.fingerprint => Ok(Some(id)),
            Some(_) => {
                Err(Error::from_kind(Kind::AlreadyExists)
                    .context("submission fingerprint mismatch"))
            },
        }
    }
}
