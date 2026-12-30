//! Writes the application outbox in a transaction that the caller commits.

use sqlx::{Postgres, Transaction};

use super::scope::Scope;
use crate::{Error, Kind, Result, postgres::caller};

impl Scope {
    pub async fn write_in(self, tx: &mut Transaction<'_, Postgres>) -> Result<()> {
        let store = self.app.postgres()?;
        if !self.meta.id.is_nil() || !self.output.after_commit.is_empty() {
            return Err(Error::from_kind(Kind::FailedPrecondition)
                .context("write_in requires an application outbox with only durable messages"));
        }

        let _permit = self.app.admit()?;
        let started = self.app.start().await?;

        caller::write_in(store, started, tx, self.output.staged).await
    }
}
