//! Opens a PostgreSQL transaction on the first request from a journal handler.

use std::sync::Arc;

use sqlx::PgConnection;

use super::{scope::Scope, state::Dispatch};
use crate::{
    Error, Kind, Result,
    journal::Backend,
    postgres::{attached::Attached, work::Work},
};

impl Dispatch {
    pub fn postgres(&self) -> Result<&Arc<Attached>> {
        match &self.journal {
            Some(Backend::Postgres(store)) => Ok(store),
            _ => Err(Error::from_kind(Kind::FailedPrecondition)
                .context("attach a PostgreSQL journal before writing in a transaction")),
        }
    }
}

impl Scope {
    pub async fn tx(&mut self) -> Result<&mut PgConnection> {
        let Some(route) = self.output.journal_route else {
            return Err(Error::from_kind(Kind::FailedPrecondition)
                .context("tx requires a delivery from the PostgreSQL journal"));
        };

        let work = match &mut self.output.work {
            Some(work) => work,
            slot => slot.insert(
                Work::begin(
                    self.app.postgres()?,
                    self.meta.id,
                    &self.app.routes[route].slots.group,
                )
                .await?,
            ),
        };

        Ok(work.connection())
    }
}
