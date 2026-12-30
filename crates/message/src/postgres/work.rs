//! A handler keeps one application connection until the journal checks its lease and commits.

use std::{sync::Arc, time::Duration};

use sqlx::{PgConnection, Postgres, Transaction, query_as};
use tokio::time::{Instant, error::Elapsed, timeout};
use uuid::Uuid;

use super::{
    attached::Attached,
    confirmation::committed,
    error::{IGNORED_SQL_ERROR, clean, diagnostic, refused, state},
    finish,
    transaction::{ATTEMPT, commit_transaction},
};
use crate::{
    Error, Result, Status,
    store::{Commit, Finish},
};

const SLOW_TRANSACTION: Duration = Duration::from_secs(2);

pub struct Work {
    journal: Arc<Attached>,
    db: Transaction<'static, Postgres>,
    _timer: Timer,
}

struct Timer {
    started: Instant,
    id: Uuid,
    group: String,
}

impl Drop for Timer {
    fn drop(&mut self) {
        if self.started.elapsed() > SLOW_TRANSACTION {
            tracing::warn!(id = %self.id, group = self.group,
                "handler transaction took more than {} seconds", SLOW_TRANSACTION.as_secs());
        }
    }
}

impl Work {
    pub async fn begin(journal: &Arc<Attached>, id: Uuid, group: &str) -> Result<Box<Self>> {
        let db = journal
            .store
            .pool
            .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
            .await?;

        Ok(Box::new(Self {
            journal: journal.clone(),
            db,
            _timer: Timer {
                started: Instant::now(),
                id,
                group: group.to_owned(),
            },
        }))
    }

    pub fn connection(&mut self) -> &mut PgConnection {
        &mut self.db
    }

    pub async fn finish(mut self: Box<Self>, result: &Finish) -> Result<Commit> {
        let (commit, xid) = timeout(ATTEMPT, self.prepare(result))
            .await
            .unwrap_or_else(|e| Err(e.into()))
            .map_err(failed)?;
        if let Some(xid) = xid {
            if let Err(error) = commit_transaction(self.db).await {
                let message = result.outputs().first().map(|m| m.meta.id);
                if !committed(|| self.journal.store.worker(), &xid, message).await? {
                    return Err(failed(error));
                }
            }

            result.record_outputs(&commit);
        } else if !matches!(commit, Commit::Lost) {
            // Expiry and rejected outputs must be settled again without the handler's writes.
            return Ok(commit);
        }

        self.journal.settled(&result.lease);

        Ok(commit)
    }

    async fn prepare(&mut self, result: &Finish) -> Result<(Commit, Option<String>)> {
        let db = &mut *self.db;
        // Save the search path for deferred triggers. Settlement has its own deadline.
        let (id, path, isolation): (Uuid, String, String) = query_as(
            "WITH saved AS MATERIALIZED (
                SELECT id, pg_catalog.current_setting('search_path') AS path,
                       pg_catalog.current_setting('transaction_isolation') AS isolation
                FROM kelson_message.journal)
             SELECT id, path, isolation,
                    pg_catalog.set_config('search_path', 'pg_catalog, pg_temp', true),
                    pg_catalog.set_config('idle_in_transaction_session_timeout', '30s', true),
                    pg_catalog.set_config('lock_timeout', '0', true)
             FROM saved",
        )
        .fetch_one(&mut *db)
        .await?;
        if id != self.journal.store.id || isolation != "read committed" {
            return Err(refused("use READ COMMITTED on the same journal"));
        }

        let commit = finish::settle(db, result).await?;
        if !matches!(
            commit,
            Commit::Stored {
                status: Status::Succeeded,
                ..
            }
        ) {
            return Ok((commit, None));
        }

        let (xid, _): (String, String) = query_as(
            "SELECT pg_current_xact_id_if_assigned()::text, set_config('search_path', $1, true)",
        )
        .bind(path)
        .fetch_one(db)
        .await?;

        Ok((commit, Some(xid)))
    }
}

// Deferred constraints and role changes can fail after the handler returns.
fn failed(error: Error) -> Error {
    if state(&error) == Some("25P02") {
        return refused(IGNORED_SQL_ERROR);
    }

    if !error.is::<sqlx::Error>() && !error.is::<Elapsed>() {
        return error;
    }

    let mut context = diagnostic("handler transaction could not commit", state(&error));
    if let Some(name) = error
        .downcast_ref::<sqlx::Error>()
        .and_then(sqlx::Error::as_database_error)
        .and_then(|db| db.constraint())
    {
        context.push_str(&format!(", constraint {name}"));
    }

    let error = clean(error);

    Error::from_kind(error.kind())
        .with_handler_retry(error.handler_retry())
        .context(context)
}
