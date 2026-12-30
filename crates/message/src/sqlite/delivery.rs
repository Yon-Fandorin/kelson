//! Claims ready deliveries for routes with free slots and returns or expires the rest.

use rusqlite::{OptionalExtension, params};

use super::journal::Journal;
use crate::{
    Delivery, Queue, Result, Status,
    journal::{Unreadable, stored_kind, time},
    store::{Batch, Claim, Lease, ReadyAt, Slots},
};

// Keep the fixed LIMIT in the SQL so SQLite can plan for a page of 128 deliveries.
const EXPIRE: &str = "SELECT grp, seq, attempt, name, d.topic, d.version, m.kind
    FROM deliveries d JOIN groups g ON g.id = d.grp JOIN messages m USING(seq)
    WHERE d.expires <= ? AND NOT lease AND finished IS NULL AND state != 'blocked'
    ORDER BY d.expires LIMIT 128";

impl Journal {
    pub fn claim(&self, (slots, total): &(Vec<Slots>, usize)) -> Result<(Batch, Vec<Unreadable>)> {
        let now = self.now()?;
        let mut unreadable = Vec::new();
        let expired = self.expire(now, slots, &mut unreadable)?;
        let mut claimed = Vec::new();
        for slot in slots.iter().filter(|s| s.available > 0) {
            if claimed.len() == *total {
                break;
            }

            let Some(grp) = self.group(slot)? else {
                continue;
            };

            let mut remaining = slot.available.min(*total - claimed.len());
            while remaining > 0 {
                let candidates = self
                    .db
                    .prepare_cached(
                        "SELECT seq, run + 1, attempt, stops FROM deliveries
                         WHERE grp = ? AND topic = ? AND version = ? AND head AND NOT lease
                           AND finished IS NULL AND state != 'blocked' AND ready <= ?
                           AND (expires IS NULL OR expires > ?)
                         ORDER BY ready, seq LIMIT ?",
                    )?
                    .query_map(
                        params![grp, slot.topic, slot.version, now, now, remaining as i64],
                        |r| Ok((r.get(0)?, r.get::<_, i64>(1)?, r.get(2)?, r.get(3)?)),
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let mut refill = false;
                for (seq, run, attempt, interruptions) in candidates {
                    let Some(message) = self.message(
                        (grp, seq),
                        &slot.group,
                        Some(slot.topic),
                        attempt,
                        now,
                        &mut unreadable,
                    )?
                    else {
                        refill = true;
                        continue;
                    };

                    self.db
                        .prepare_cached(
                            "UPDATE deliveries SET run = run + 1, pinned = 1, lease = 1
                             WHERE grp = ? AND seq = ?",
                        )?
                        .execute(params![grp, seq])?;
                    let lease = Lease {
                        group: slot.group.clone(),
                        seq: seq.try_into()?,
                        run: u64::try_from(run)?,
                    };

                    claimed.push(Claim {
                        route: slot.route,
                        lease,
                        message,
                        interruptions,
                        signals: None,
                    });

                    remaining -= 1;
                }

                if !refill {
                    break;
                }
            }
        }

        Ok((Batch { claimed, expired }, unreadable))
    }

    fn expire(
        &self,
        now: i64,
        slots: &[Slots],
        unreadable: &mut Vec<Unreadable>,
    ) -> Result<Vec<Delivery>> {
        let due = self
            .db
            .prepare_cached(EXPIRE)?
            .query_map([now], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get(5)?,
                    r.get::<_, String>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut expired = Vec::new();
        for (grp, seq, attempt, group, topic, version, kind) in due {
            let requested = slots.iter().find(|s| {
                s.matches(&group, &topic, version)
                    && stored_kind(s.kind).ok() == Some(kind.as_str())
            });

            let Some(message) = self.message(
                (grp, seq),
                &group,
                requested.map(|s| s.topic),
                attempt,
                now,
                unreadable,
            )?
            else {
                continue;
            };

            self.end(grp, seq, "expired", now)?;
            if requested.is_none() {
                tracing::debug!(id = %message.meta.id, %group, %topic, version, "unrequested delivery expired");
                continue;
            }

            expired.push(Delivery {
                queue: Queue::Journal,
                meta: message.meta,
                group,
                status: Status::Expired,
                delay: None,
                retry: None,
                error: None,
            });
        }

        Ok(expired)
    }

    pub fn next_ready(&self, slots: &[Slots]) -> Result<Option<ReadyAt>> {
        let mut next: Option<i64> = self
            .db
            .prepare_cached(
                "SELECT min(expires) FROM deliveries WHERE expires IS NOT NULL AND NOT lease
                 AND finished IS NULL AND state != 'blocked'",
            )?
            .query_row([], |r| r.get(0))?;

        for slot in slots.iter().filter(|s| s.available > 0) {
            let Some(grp) = self.group(slot)? else {
                continue;
            };

            let ready: Option<i64> = self
                .db
                .prepare_cached(
                    "SELECT min(ready) FROM deliveries WHERE grp = ?
                     AND topic = ? AND version = ? AND head AND NOT lease AND finished IS NULL
                     AND state != 'blocked'",
                )?
                .query_row(params![grp, slot.topic, slot.version], |r| r.get(0))?;
            next = next.into_iter().chain(ready).min();
        }

        Ok(next.map(|ns| ReadyAt {
            wall: time(ns),
            monotonic: None,
        }))
    }

    fn group(&self, slot: &Slots) -> Result<Option<i64>> {
        Ok(self
            .lookup(&slot.group, slot.topic, slot.version, slot.kind)?
            .map(|(group, _)| group))
    }

    pub fn release(&self, lease: &Lease) -> Result<()> {
        let seq = i64::try_from(lease.seq)?;
        let cancelled = self
            .db
            .prepare_cached(
                "UPDATE deliveries SET lease = 0 WHERE grp = (SELECT id FROM groups WHERE name = ?)
                 AND seq = ? AND run = ? AND lease RETURNING grp, cancel",
            )?
            .query_row(params![lease.group, seq, i64::try_from(lease.run)?], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;

        if let Some((grp, true)) = cancelled {
            self.end(grp, seq, "cancelled", self.now()?)?;
        }

        Ok(())
    }

    pub fn recover(&self) -> Result<()> {
        let cancelled = self
            .db
            .prepare("SELECT grp, seq FROM deliveries WHERE lease AND cancel")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (grp, seq) in cancelled {
            self.end(grp, seq, "cancelled", self.now()?)?;
        }

        self.db.execute(
            "UPDATE deliveries SET lease = 0, stops = min(stops + 1, 4294967295) WHERE lease",
            [],
        )?;

        Ok(())
    }
}
