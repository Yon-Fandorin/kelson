//! Maintains one runnable head per ordered key.

use rusqlite::params;

use super::journal::Journal;
use crate::{Error, Rejection, Result};

impl Journal {
    pub fn enqueue(&self, grp: i64, seq: i64, ordered: bool) -> Result<()> {
        let (key, ord) = self
            .db
            .prepare_cached(
                "INSERT INTO deliveries(grp, seq, topic, version, key, head, ord, ready, expires)
                 SELECT ?1, seq, topic, version, CASE WHEN ?4 THEN key END,
                        NOT ?4 OR key IS NULL,
                        max(appended, coalesce(visible, 0)), coalesce(visible, min(appended, ?3)), expires
                 FROM messages WHERE seq = ?2
                 ON CONFLICT(grp, seq) DO UPDATE SET attempt = 1, state = 'pending', finished = NULL,
                     key = excluded.key, head = excluded.head, pinned = 0, stops = 0, ready = excluded.ready
                 RETURNING key, ord",
            )?
            .query_row(params![grp, seq, self.now()?, ordered], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get(1)?))
            })?;

        if let Some(key) = key {
            self.line_up(grp, seq, Some(&key), ord, false)?;
        }

        Ok(())
    }

    // A previously started, manually retried job takes precedence over unstarted work.
    pub fn line_up(
        &self,
        grp: i64,
        seq: i64,
        key: Option<&str>,
        ord: i64,
        retry: bool,
    ) -> Result<()> {
        if let Some(key) = key {
            self.db.prepare_cached(
                "UPDATE deliveries SET head = 0 WHERE grp = ? AND key = ? AND head AND NOT pinned
                 AND (? OR (ord, seq) > (?, ?))",
            )?.execute(params![grp, key, retry, ord, seq])?;
        }

        let changed = self
            .db
            .prepare_cached(
                "UPDATE deliveries SET head = 1, pinned = ?4 WHERE grp = ?1 AND seq = ?2
                 AND NOT EXISTS (SELECT 1 FROM deliveries WHERE grp = ?1 AND key = ?3 AND head)",
            )?
            .execute(params![grp, seq, key, retry])?;
        if retry && changed == 0 {
            return Err(Error::from_coded(Rejection::KeyHeld));
        }

        Ok(())
    }

    pub fn end(&self, grp: i64, seq: i64, state: &str, now: i64) -> Result<()> {
        let key: Option<String> = self
            .db
            .prepare_cached(
                "UPDATE deliveries SET head = 0, pinned = 0, lease = 0, cancel = 0,
                        stops = 0, state = ?, finished = ?
                 WHERE grp = ? AND seq = ? RETURNING key",
            )?
            .query_row(params![state, now, grp, seq], |r| r.get(0))?;
        if let Some(key) = key {
            // Cancelling or expiring a follower must leave a pinned head alone.
            self.db
                .prepare_cached(
                    "UPDATE deliveries SET head = 1 WHERE grp = ?1 AND seq = (
                         SELECT seq FROM deliveries WHERE grp = ?1 AND key = ?2 AND finished IS NULL
                         ORDER BY ord, seq LIMIT 1)
                     AND NOT EXISTS (SELECT 1 FROM deliveries WHERE grp = ?1 AND key = ?2 AND head)",
                )?
                .execute(params![grp, key])?;
        }

        Ok(())
    }
}
