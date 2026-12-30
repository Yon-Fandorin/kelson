//! Lists subscriptions and applies replay and removal in the writer's transaction order.

use rusqlite::{OptionalExtension, params};

use super::{error::refused, journal::Journal};
use crate::{
    Error, Kind, MessageKind, Rejection, Replay, Result, Subscription, SubscriptionInfo,
    journal::{range, stored_kind, time},
};

impl Journal {
    pub fn subscriptions(&self, (): &()) -> Result<Vec<(SubscriptionInfo, MessageKind)>> {
        let mut stmt = self.db.prepare(
            "SELECT name, s.topic, s.version, count(d.seq), min(m.appended), seen, s.kind = 'command'
             FROM subscriptions s JOIN groups g ON g.id = s.grp
             LEFT JOIN deliveries d INDEXED BY unfinished
                 ON (d.grp, d.topic, d.version) = (s.grp, s.topic, s.version)
                 AND d.finished IS NULL
             LEFT JOIN messages m ON m.seq = d.seq
             GROUP BY s.grp, s.topic, s.version ORDER BY name, s.topic, s.version",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                SubscriptionInfo {
                    subscription: Subscription {
                        group: r.get(0)?,
                        topic: r.get(1)?,
                        version: r.get(2)?,
                    },
                    pending: r.get::<_, i64>(3)? as u64,
                    oldest: r.get::<_, Option<i64>>(4)?.map(time),
                    seen: time(r.get(5)?),
                },
                if r.get(6)? {
                    MessageKind::Command
                } else {
                    MessageKind::Event
                },
            ))
        })?;

        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn subscriber(&self, sub: &Subscription) -> Result<(i64, bool, String)> {
        self.db
            .query_row(
                "SELECT grp, ordered, kind FROM subscriptions
             WHERE grp = (SELECT id FROM groups WHERE name = ?) AND topic = ? AND version = ?",
                params![sub.group, sub.topic, sub.version],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| Error::from_kind(Kind::NotFound).context("no such subscription"))
    }

    pub fn remove(&self, (sub, active): &(Subscription, Option<MessageKind>)) -> Result<usize> {
        let (grp, _, kind) = self.subscriber(sub)?;
        if let Some(active) = active
            && stored_kind(*active)? == kind
        {
            return Err(refused("remove the handler first"));
        }

        let pending = self
            .db
            .prepare(
                "SELECT seq, lease FROM deliveries INDEXED BY unfinished
                 WHERE grp = ? AND topic = ? AND version = ? AND finished IS NULL",
            )?
            .query_map(params![grp, sub.topic, sub.version], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let now = self.now()?;
        for &(seq, running) in &pending {
            if running {
                return Err(Error::from_coded(Rejection::Running));
            }

            // Retain the last run number until the original is pruned.
            self.end(grp, seq, "discarded", now)?;
        }

        self.db.execute(
            "DELETE FROM subscriptions WHERE grp = ? AND topic = ? AND version = ?",
            params![grp, sub.topic, sub.version],
        )?;

        Ok(pending.len())
    }

    pub fn replay(&self, (sub, request): &(Subscription, Replay)) -> Result<usize> {
        let (grp, ordered, kind) = self.subscriber(sub)?;
        if kind != "event" {
            return Err(refused("only event subscriptions can replay events"));
        }

        let (start, end, finished) = range(request);
        if start > end {
            return Ok(0);
        }

        let jobs = self
            .db
            .prepare(
                "SELECT m.seq, d.seq IS NOT NULL FROM messages m
                 LEFT JOIN deliveries d ON d.seq = m.seq AND d.grp = ?1
                 WHERE m.kind = 'event' AND m.topic = ?2 AND m.version = ?3
                   AND m.seq BETWEEN ?4 AND ?5
                   AND (d.seq IS NULL OR d.state = 'discarded' OR (?6 AND d.finished IS NOT NULL))
                 ORDER BY m.seq",
            )?
            .query_map(
                params![
                    grp,
                    sub.topic,
                    sub.version,
                    start as i64,
                    end as i64,
                    finished
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        for &(seq, again) in &jobs {
            if again {
                self.db
                    .prepare_cached("DELETE FROM failures WHERE grp = ? AND seq = ?")?
                    .execute(params![grp, seq])?;
            }

            self.enqueue(grp, seq, ordered)?;
        }

        Ok(jobs.len())
    }
}
