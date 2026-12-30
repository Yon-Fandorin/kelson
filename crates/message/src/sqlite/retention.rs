//! Each sweep examines at most one page of originals, including ones without recipients.

use std::sync::atomic::Ordering::Relaxed;

use rusqlite::params;

use super::journal::Journal;
use crate::{Result, Retention, journal::cutoffs};

const PAGE: usize = 1000;

#[derive(Debug, PartialEq)]
pub struct Sweep {
    pub removed: usize,
    pub more: bool,
}

impl Journal {
    pub fn prune(&self, retention: &Retention) -> Result<Sweep> {
        let now = self.now()?;
        let (completed, failed) = cutoffs(retention, now);

        let mut page = self
            .db
            .prepare_cached(
                "SELECT m.seq, CASE
                     WHEN NOT EXISTS (SELECT 1 FROM deliveries d WHERE d.seq = m.seq AND d.state != 'discarded')
                     THEN max(appended, coalesce(visible, 0)) <= ?1
                     ELSE NOT EXISTS (
                         SELECT 1 FROM deliveries d WHERE d.seq = m.seq
                         AND (finished IS NULL OR finished > CASE state WHEN 'dead' THEN ?2 ELSE ?1 END)
                     ) END
                 FROM messages m WHERE m.seq > (SELECT swept FROM journal) ORDER BY m.seq LIMIT ?3",
            )?
            .query_map(params![completed, failed, PAGE as i64 + 1], |r| {
                Ok((r.get::<_, i64>(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = page.len() > PAGE;
        page.truncate(PAGE);

        let mut removed = 0;
        for &(seq, expired) in &page {
            if expired {
                removed += self
                    .db
                    .prepare_cached("DELETE FROM messages WHERE seq = ?")?
                    .execute([seq])?;
            }
        }

        let next = if more { page[PAGE - 1].0 } else { 0 };
        self.db
            .execute("UPDATE journal SET swept = ?1 WHERE swept != ?1", [next])?;

        Ok(Sweep { removed, more })
    }

    // Use a separate transaction for each step so the writer can reuse the WAL.
    pub fn reclaim(&self, (): &()) -> Result<bool> {
        if !self.low_space.load(Relaxed) {
            return Ok(false);
        }

        let mut step = self.db.prepare_cached("PRAGMA incremental_vacuum(256)")?;
        let mut pages = step.query([])?;
        let mut reclaimed = false;
        while pages.next()?.is_some() {
            reclaimed = true;
        }

        Ok(reclaimed)
    }
}
