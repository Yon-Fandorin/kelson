//! Looks up and cancels one command by its ID.

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::{journal::Journal, query::status};
use crate::{CancelDecision, CommandId, Result, Status};

impl Journal {
    pub fn status(&self, id: &Uuid) -> Result<Option<Status>> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT state, lease FROM messages JOIN deliveries USING(seq)
                 WHERE id = ? AND kind = 'command'",
            )?
            .query_row([id], |r| status(r.get_ref(0)?.as_str()?, r.get(1)?))
            .optional()?)
    }

    pub fn cancel(&self, id: &CommandId) -> Result<Option<CancelDecision>> {
        let now = self.now()?;
        let row = self
            .db
            .prepare_cached(
                "SELECT grp, seq, lease, cancel, state, finished IS NOT NULL, d.expires <= ?
                 FROM messages m JOIN deliveries d USING(seq) WHERE id = ? AND kind = 'command'",
            )?
            .query_row(params![now, id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, bool>(5)?,
                    r.get::<_, Option<bool>>(6)?,
                ))
            })
            .optional()?;
        let Some((grp, seq, running, requested, state, finished, expired)) = row else {
            return Ok(None);
        };

        let decision = if state == "cancelled" {
            CancelDecision::Cancelled
        } else if finished || state == "blocked" {
            CancelDecision::TooLate
        } else if requested {
            CancelDecision::AlreadyRequested
        } else if running {
            self.db
                .prepare_cached("UPDATE deliveries SET cancel = 1 WHERE grp = ? AND seq = ?")?
                .execute(params![grp, seq])?;
            CancelDecision::Requested
        } else if expired == Some(true) {
            self.end(grp, seq, "expired", now)?;
            CancelDecision::TooLate
        } else {
            self.end(grp, seq, "cancelled", now)?;
            CancelDecision::Cancelled
        };

        Ok(Some(decision))
    }
}
