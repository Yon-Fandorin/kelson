//! Opens the application and worker pools on the same compatible PostgreSQL primary.

use sqlx::{PgPool, postgres::PgPoolOptions, query_as};
use uuid::Uuid;

use super::{
    error::{GRANTS, clean, refused},
    schema::{FORMAT, header},
    transaction::begin,
};
use crate::Result;

/// A PostgreSQL journal with up to two private connections for worker operations.
///
/// Run `PgStore::migrate(&admin_pool).await?` once during deployment. At startup,
/// attach the journal with `app.journal(PgStore::open(pool.clone()).await?)?;`.
/// Start a worker first to register command handlers. A server that only sends
/// durable messages can then use the same journal without local handlers.
///
/// Use [`Dispatcher::send_in`](crate::Dispatcher::send_in) to queue a command in an
/// application transaction. Each handler using [`Cx::tx`](crate::Cx::tx) holds one
/// application connection. Set [`Worker::concurrency`](crate::Worker::concurrency)
/// low enough to leave room for other requests.
///
/// Split large replays into sequence ranges. Replaying events or removing a
/// subscription can take up to 1,024 ordering-key locks in addition to table
/// and index locks. Check `max_locks_per_transaction` and `max_connections`
/// before overlapping large operations on a small server.
#[derive(Clone, Debug)]
pub struct PgStore(Database);

// The operations of the journal reach both pools and the journal ID through this type.
#[derive(Clone, Debug)]
pub struct Database {
    pub pool: PgPool,
    pub id: Uuid,
    worker_pool: PgPool,
}

impl Database {
    // Refresh credentials before the worker pool opens any new connections.
    pub fn worker(&self) -> &PgPool {
        self.worker_pool
            .set_connect_options((*self.pool.connect_options()).clone());

        &self.worker_pool
    }
}

impl From<PgStore> for Database {
    fn from(store: PgStore) -> Self {
        store.0
    }
}

impl PgStore {
    /// Opens a journal installed by [`Self::migrate`] on a writable primary.
    ///
    /// Worker connections use the pool's connection options independently of its hooks.
    ///
    /// # Errors
    ///
    /// Returns an error if either pool cannot read and write the same compatible journal.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn open(pool: PgPool) -> Result<Self> {
        let id = check(&pool).await.map_err(clean)?;
        let worker = PgPoolOptions::new()
            .max_connections(2)
            .connect_lazy_with((*pool.connect_options()).clone());
        if check(&worker).await.map_err(clean)? != id {
            return Err(refused(
                "point both the pool and its connection options at the same journal",
            ));
        }

        Ok(Self(Database {
            pool,
            id,
            worker_pool: worker,
        }))
    }
}

async fn check(pool: &PgPool) -> Result<Uuid> {
    let mut tx = begin(pool).await?;
    let (id, format) = header(&mut tx).await?;
    if format < FORMAT {
        return Err(refused(format!(
            "run PgStore::migrate to upgrade journal format {format} to {FORMAT}"
        )));
    }

    let (writable, tables, functions): (bool, bool, bool) =
        query_as(include_str!("privileges.sql"))
            .fetch_one(&mut *tx)
            .await?;
    if !writable {
        return Err(refused(
            "connect to a writable PostgreSQL primary with read-only mode disabled",
        ));
    }

    if !tables {
        return Err(refused(GRANTS));
    }

    if !functions {
        return Err(refused(
            "grant EXECUTE on transaction advisory locks, pg_current_xact_id_if_assigned, \
             pg_is_in_recovery and pg_xact_status",
        ));
    }

    tx.rollback().await?;

    Ok(id)
}

#[cfg(test)]
mod tests;
