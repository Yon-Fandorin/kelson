//! Applies deadlines and retry policies to journal writes.

use std::time::Duration;

use sqlx::{Connection, PgConnection, PgPool, query_scalar};
use tokio::time::{Instant, sleep, timeout_at};
use uuid::Uuid;

use super::{
    confirmation::committed,
    error::{clean, refused, state, transient},
    transaction::{ATTEMPT, begin_sql, commit_transaction},
    warning::warning_due,
};
use crate::{
    Error, Kind, Result,
    store::{LOCK_WAIT, Submit},
};

#[derive(Clone, Copy)]
pub enum Policy {
    Install,
    Admin(Instant),
    Admission(Instant, Option<Uuid>),
    Worker(Option<Uuid>),
    Finish(Instant),
}

impl Policy {
    fn is_worker(&self) -> bool {
        matches!(self, Self::Worker(_) | Self::Finish(_))
    }

    pub fn deadline(self) -> Option<Instant> {
        match self {
            Self::Install | Self::Worker(_) | Self::Finish(_) => None,
            Self::Admin(start) => Some(start + ATTEMPT),
            Self::Admission(start, _) => Some(start + LOCK_WAIT),
        }
    }

    // Derive both the deadline and the commit check from the submission.
    pub fn submit(start: Instant, request: &Submit) -> Self {
        match request {
            Submit::New { messages, .. } => {
                Self::Admission(start, messages.first().map(|m| m.meta.id))
            },
            Submit::FollowUp(messages) => Self::Worker(messages.first().map(|m| m.meta.id)),
        }
    }
}

// Only the database work may be repeated. Keep effects outside PostgreSQL until this returns.
pub async fn write<'a, I: ?Sized, T>(
    pool: impl Fn() -> &'a PgPool,
    policy: Policy,
    input: &I,
    mut op: impl AsyncFnMut(&mut PgConnection, &I) -> Result<T>,
) -> Result<T> {
    let until = policy.deadline();
    let worker = policy.is_worker();
    let mut delay = 10;
    let mut warn = Instant::now();
    loop {
        if until.is_some_and(|end| Instant::now() >= end) {
            return Err(Error::from_kind(Kind::Unavailable).context("PostgreSQL journal timed out"));
        }

        let end = until.or_else(|| worker.then(|| Instant::now() + ATTEMPT));
        let error = match attempt(&pool, end, policy, input, &mut op).await {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };

        // Let the scheduler retry blocked outcomes in a separate batch.
        if matches!(policy, Policy::Finish(_)) && state(&error) == Some("55P03") {
            return Err(error);
        }

        let retry = matches!(state(&error), Some("40P01" | "40001")) || worker && transient(&error);
        if matches!(policy, Policy::Install) && state(&error) == Some("42501") {
            return Err(refused(
                "grant CREATE on the database to the deployment role (SQLSTATE 42501)",
            ));
        }

        if !retry || matches!(policy, Policy::Admin(_)) {
            return Err(clean(error));
        }

        if worker && warning_due(&mut warn) {
            tracing::warn!(sqlstate = state(&error), "retrying journal operation");
        }

        let pause = Duration::from_millis(delay + getrandom::u64().unwrap_or_default() % 10);
        sleep(until.map_or(pause, |end| {
            pause.min(end.saturating_duration_since(Instant::now()))
        }))
        .await;
        delay = (delay * 2).min(500);
    }
}

async fn attempt<'a, I: ?Sized, T>(
    pool: impl Fn() -> &'a PgPool,
    end: Option<Instant>,
    policy: Policy,
    input: &I,
    op: &mut impl AsyncFnMut(&mut PgConnection, &I) -> Result<T>,
) -> Result<T> {
    // Borrow the connection so we can discard it before confirming, even with a one-slot pool.
    let mut conn = None;
    let (error, pending) = {
        let prepare = async {
            let db = conn.insert(pool().acquire().await?);
            // Leave time for PostgreSQL to report a lock timeout before we drop the connection.
            // Only installation waits indefinitely for its advisory lock.
            let ms = match (policy, end) {
                (Policy::Admission(..), Some(end)) => {
                    let left = end.saturating_duration_since(Instant::now()).as_millis();

                    left.saturating_sub(100).max(1)
                },
                (Policy::Install, _) => 0,
                (Policy::Finish(until), _) => until
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .max(1),
                _ => LOCK_WAIT.as_millis(),
            };

            let mut tx = db.begin_with(begin_sql(ms)).await?;
            let value = op(&mut tx, input).await?;
            let xid: Option<String> = query_scalar("SELECT pg_current_xact_id_if_assigned()::text")
                .fetch_one(&mut *tx)
                .await?;

            Ok((tx, xid, value))
        };

        let prepared = match end {
            Some(end) => timeout_at(end, prepare)
                .await
                .unwrap_or_else(|e| Err(e.into())),
            None => prepare.await,
        };

        match prepared {
            Err(e) => (e, None),
            Ok((tx, xid, value)) => {
                // The admission deadline no longer applies once COMMIT can reach the server.
                match commit_transaction(tx).await {
                    Ok(()) => return Ok(value),
                    Err(error) => (error, Some((xid, value))),
                }
            },
        }
    };

    if let Some(db) = conn
        && state(&error) != Some("55P03")
        && (pending.is_some() || transient(&error))
    {
        drop(db.detach());
    }

    if let Some((xid, value)) = pending {
        // Without an assigned transaction ID there were no changes to lose.
        let Some(xid) = xid else { return Ok(value) };

        let message = match policy {
            Policy::Admission(_, id) | Policy::Worker(id) => id,
            _ => None,
        };

        if committed(pool, &xid, message).await? {
            return Ok(value);
        }
    }

    Err(error)
}

#[cfg(test)]
mod tests;
