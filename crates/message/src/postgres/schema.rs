//! Installs the journal schema and checks its format for compatibility.

use sqlx::{AssertSqlSafe, PgConnection, PgPool, query_as, query_scalar, raw_sql};
use uuid::Uuid;

use super::{
    error::refused,
    store::PgStore,
    write::{Policy, write},
};
use crate::{Result, store::LOCK_WAIT};

// Each script installs the next format and records its minimum reader in the same transaction.
const MIGRATIONS: &[&str] = &[include_str!("1.sql")];
pub const FORMAT: i32 = MIGRATIONS.len() as i32;

impl PgStore {
    /// Installs or upgrades the journal in the `kelson_message` schema during deployment.
    /// Installation into a pre-created schema is unsupported.
    ///
    /// # Errors
    ///
    /// Returns an error if the format is incompatible or installation fails.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn migrate(pool: &PgPool) -> Result<()> {
        let source = || pool;
        write(source, Policy::Install, &(), async |db, _| {
            // The single bigint lock is disjoint from the journal's two-integer locks.
            raw_sql(AssertSqlSafe(format!(
                "SELECT pg_advisory_xact_lock(hashtext('kelson_message')::bigint);
                 SET LOCAL lock_timeout = {}",
                LOCK_WAIT.as_millis()
            )))
            .execute(&mut *db)
            .await?;
            let exists = query_scalar("SELECT to_regclass('kelson_message.journal') IS NOT NULL")
                .fetch_one(&mut *db)
                .await?;
            let installed = if exists { header(db).await?.1 } else { 0 };
            for &sql in MIGRATIONS.iter().skip(installed as usize) {
                raw_sql(sql).execute(&mut *db).await?;
            }

            Ok(())
        })
        .await
    }
}

pub async fn header(db: &mut PgConnection) -> Result<(Uuid, i32)> {
    let row: Option<(Uuid, i32, i32)> =
        query_as("SELECT id, format, min_reader FROM kelson_message.journal")
            .fetch_optional(db)
            .await?;
    let Some((id, format, reader)) = row else {
        return Err(refused("restore the missing kelson_message.journal row"));
    };

    if id.is_nil() || reader < 1 || reader > format {
        return Err(refused("restore the invalid kelson_message.journal row"));
    }

    if reader > FORMAT {
        return Err(refused(format!(
            "journal format {format} needs reader {reader}, upgrade kelson-message (reader {FORMAT})"
        )));
    }

    Ok((id, format))
}
