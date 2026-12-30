//! Retries or releases one final failure.

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::journal::Journal;
use crate::{Error, Rejection, Result, rejection};

impl Journal {
    pub fn retry_dead(&self, target: &(String, Uuid)) -> Result<()> {
        let (group, id) = target;
        let now = self.now()?;
        let (grp, seq, key, ord, blocked) = self
            .db
            .prepare(
                "UPDATE deliveries SET state = 'pending', finished = NULL, attempt = attempt + 1,
                 ready = max(?1, coalesce((SELECT visible FROM messages WHERE id = ?2), 0))
                 WHERE grp = (SELECT id FROM groups WHERE name = ?3)
                   AND seq = (SELECT seq FROM messages WHERE id = ?2)
                   AND EXISTS (
                       SELECT 1 FROM subscriptions s JOIN messages m ON m.id = ?2
                       WHERE (s.grp, s.topic, s.version, s.kind) =
                             (deliveries.grp, deliveries.topic, deliveries.version, m.kind))
                   AND state IN ('blocked', 'dead') AND attempt < 4294967295
                   AND (expires IS NULL OR expires > ?1)
                 RETURNING grp, seq, key, ord, head",
            )?
            .query_row(params![now, id, group], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get(3)?,
                    r.get::<_, bool>(4)?,
                ))
            })
            .optional()?
            .ok_or_else(|| self.retry_rejection(group, id, now))?;

        if !blocked {
            self.line_up(grp, seq, key.as_deref(), ord, true)?;
        }

        Ok(())
    }

    fn retry_rejection(&self, group: &str, id: &Uuid, now: i64) -> Error {
        let reason = self
            .db
            .query_row(
                "SELECT state, expires, attempt, lease
             FROM deliveries JOIN groups ON groups.id = grp
             WHERE name = ? AND seq = (SELECT seq FROM messages WHERE id = ?)",
                params![group, id],
                |row| {
                    Ok(match row.get_ref(0)?.as_str()? {
                        _ if row.get::<_, bool>(3)? => Rejection::Running,
                        "expired" => Rejection::Expired,
                        "dead" | "blocked"
                            if row.get::<_, Option<i64>>(1)?.is_some_and(|end| end <= now) =>
                        {
                            Rejection::Expired
                        },
                        "dead" | "blocked" if row.get::<_, u32>(2)? == u32::MAX => {
                            Rejection::NoAttemptLeft
                        },
                        "dead" | "blocked" => Rejection::NoHandler,
                        _ => Rejection::NotDead,
                    })
                },
            )
            .optional();

        match reason {
            Ok(Some(reason)) => Error::from_coded(reason),
            Ok(None) => rejection::missing(group, *id),
            Err(error) => error.into(),
        }
    }

    pub fn release_dead(&self, target: &(String, Uuid)) -> Result<()> {
        let (group, id) = target;
        let (grp, seq, blocked) = self
            .db
            .query_row(
                "SELECT grp, seq, state = 'blocked' FROM deliveries WHERE grp = (SELECT id FROM groups WHERE name = ?)
                 AND seq = (SELECT seq FROM messages WHERE id = ?)",
                params![group, id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, bool>(2)?)),
            )
            .optional()?
            .ok_or_else(|| rejection::missing(group, *id))?;

        if !blocked {
            return Err(Error::from_coded(Rejection::NotBlocked));
        }

        self.end(grp, seq, "dead", self.now()?)
    }
}
