//! Applies each live lease and its outputs together.

use rusqlite::{OptionalExtension, params};

use super::journal::Journal;
use crate::{
    Error, ErrorRecord, Kind, Result, Status,
    journal::{after, effective, failure},
    store::{Commit, Finish, Outcome},
};

impl Journal {
    pub fn finish(&self, results: &[Finish]) -> Result<Vec<Commit>> {
        results.iter().map(|result| self.commit(result)).collect()
    }

    fn commit(&self, result: &Finish) -> Result<Commit> {
        let lease = &result.lease;
        let (Ok(seq), Ok(run)) = (i64::try_from(lease.seq), i64::try_from(lease.run)) else {
            return Ok(Commit::Lost);
        };

        let now = self.now()?;
        let live = self
            .db
            .prepare_cached(
                "SELECT grp, attempt, key IS NOT NULL, cancel, coalesce(expires <= ?, 0)
                 FROM deliveries WHERE grp = (SELECT id FROM groups WHERE name = ?)
                 AND seq = ? AND run = ? AND lease",
            )?
            .query_row(params![now, lease.group, seq, run], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            })
            .optional()?;
        let Some((grp, attempt, ordered, cancel, elapsed)) = live else {
            return Ok(Commit::Lost);
        };

        let outcome = effective(&result.outcome, cancel, elapsed);
        let block = result.block_key && ordered;
        let mut outputs = Vec::new();
        let mut replacement = None;
        let status = match outcome {
            Outcome::Succeeded(messages) if !messages.is_empty() => {
                self.db.execute_batch("SAVEPOINT outputs")?;
                match self.append(messages) {
                    Ok(stored) => {
                        self.db.execute_batch("RELEASE outputs")?;
                        outputs = stored;
                        self.end(grp, seq, "done", now)?;
                        Status::Succeeded
                    },
                    Err(error) if error.kind() != Kind::Internal => {
                        self.db
                            .execute_batch("ROLLBACK TO outputs; RELEASE outputs")?;
                        replacement = Some(self.fail(grp, seq, now, &error, block)?.into());
                        Status::Dead
                    },
                    Err(error) => return Err(error),
                }
            },
            Outcome::Succeeded(_) => {
                self.end(grp, seq, "done", now)?;
                Status::Succeeded
            },
            Outcome::Retry { error, .. } | Outcome::Dead { error, .. } => {
                let (detail, retry) =
                    failure(outcome, error, i64::from(attempt), now, &mut replacement)?;
                self.failure(grp, seq, now, retry, &detail)?;
                if let Some(at) = retry {
                    self.defer(grp, seq, at, "failed")?;
                    Status::Failed
                } else {
                    self.dead(grp, seq, now, block)?;
                    Status::Dead
                }
            },
            Outcome::Snoozed(delay) => {
                self.defer(grp, seq, after(now, *delay), "snoozed")?;
                Status::Snoozed
            },
            Outcome::Cancelled => {
                self.end(grp, seq, "cancelled", now)?;
                Status::Cancelled
            },
            Outcome::Expired => {
                self.end(grp, seq, "expired", now)?;
                Status::Expired
            },
        };

        Ok(Commit::Stored {
            status,
            blocks_key: status == Status::Dead && block,
            replacement,
            outputs,
        })
    }

    pub fn fail(
        &self,
        grp: i64,
        seq: i64,
        now: i64,
        error: &Error,
        block: bool,
    ) -> Result<ErrorRecord> {
        let record = error.to_record();
        self.failure(grp, seq, now, None, &serde_json::to_string(&record)?)?;
        self.dead(grp, seq, now, block)?;

        Ok(record)
    }

    fn dead(&self, grp: i64, seq: i64, now: i64, block: bool) -> Result<()> {
        if !block {
            return self.end(grp, seq, "dead", now);
        }

        self.db
            .prepare_cached(
                "UPDATE deliveries SET state = 'blocked', lease = 0, cancel = 0, stops = 0
             WHERE grp = ? AND seq = ?",
            )?
            .execute(params![grp, seq])?;

        Ok(())
    }

    fn failure(&self, grp: i64, seq: i64, now: i64, retry: Option<i64>, error: &str) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT INTO failures(grp, seq, attempt, at, retry, error)
                 SELECT grp, seq, attempt, ?, ?, ? FROM deliveries WHERE grp = ? AND seq = ?",
            )?
            .execute(params![now, retry, error, grp, seq])?;

        Ok(())
    }

    fn defer(&self, grp: i64, seq: i64, at: i64, state: &str) -> Result<()> {
        self.db
            .prepare_cached(
                "UPDATE deliveries SET lease = 0, stops = 0, attempt = attempt + (?1 = 'failed'),
                 state = ?1, ready = max(?2, coalesce((SELECT visible FROM messages WHERE seq = ?4), 0))
                 WHERE grp = ?3 AND seq = ?4",
            )?
            .execute(params![state, at, grp, seq])?;

        Ok(())
    }
}
