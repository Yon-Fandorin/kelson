//! Registers routes and looks up a matching subscription for delivery.

use rusqlite::{OptionalExtension, params};

use super::{error::refused, journal::Journal};
use crate::{MessageKind, Ordering, Result, journal::stored_kind, store::Registration};

impl Journal {
    pub fn register(&self, routes: &[Registration]) -> Result<()> {
        let now = self.now()?;
        for route in routes {
            self.db
                .prepare_cached("INSERT INTO groups(name) VALUES (?) ON CONFLICT DO NOTHING")?
                .execute([&route.group])?;
            let changed = self
                .db
                .prepare_cached(
                    "INSERT INTO subscriptions(grp, topic, version, kind, ordered, seen)
                     SELECT id, ?2, ?3, ?4, ?5, ?6 FROM groups WHERE name = ?1
                     ON CONFLICT DO UPDATE SET seen = excluded.seen, ordered = excluded.ordered
                     WHERE kind = excluded.kind",
                )?
                .execute(params![
                    route.group,
                    route.topic,
                    route.version,
                    stored_kind(route.kind)?,
                    route.ordering == Ordering::Key,
                    now
                ])?;
            if changed == 0 {
                return Err(refused(
                    "subscription already registered for another message kind",
                ));
            }
        }

        Ok(())
    }

    pub fn lookup(
        &self,
        group: &str,
        topic: &str,
        version: u32,
        kind: MessageKind,
    ) -> Result<Option<(i64, bool)>> {
        Ok(self.db
            .prepare_cached(
                "SELECT grp, ordered FROM subscriptions WHERE grp = (SELECT id FROM groups WHERE name = ?)
                 AND topic = ? AND version = ? AND kind = ?",
            )?
            .query_row(
                params![group, topic, version, stored_kind(kind)?],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }
}
