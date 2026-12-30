//! Registers subscriptions in the journal.
//!
//! A restart with unchanged routes must not queue an exclusive lock ahead of publishers.

use std::time::Duration;

use sqlx::{AssertSqlSafe, Connection, PgConnection, query, query_scalar};
use tokio::time::{Instant, sleep};

use super::{
    error::{refused, state},
    lock,
    store::Database,
    transaction::now,
    validation::name,
    write::{Policy, write},
};
use crate::{
    Ordering, Result,
    journal::stored_kind,
    store::{LOCK_WAIT, Registration},
};

pub async fn register(store: &Database, started: Instant, routes: &[Registration]) -> Result<()> {
    if routes.is_empty() {
        return Ok(());
    }

    let policy = Policy::Admission(started, None);
    // A recovered primary can reuse the transaction ID of a lost registration.
    write(|| &store.pool, policy, routes, install).await?;

    write(|| &store.pool, policy, routes, install).await
}

async fn install(db: &mut PgConnection, routes: &[Registration]) -> Result<()> {
    let mut kinds = Vec::with_capacity(routes.len());
    for r in routes {
        name(r.topic)?;
        name(&r.group)?;
        kinds.push(stored_kind(r.kind)?);
    }

    let groups: Vec<_> = routes.iter().map(|r| r.group.as_str()).collect();
    let topics: Vec<_> = routes.iter().map(|r| r.topic).collect();
    let versions: Vec<_> = routes.iter().map(|r| i64::from(r.version)).collect();
    let ordered: Vec<_> = routes.iter().map(|r| r.ordering == Ordering::Key).collect();

    let changed: Vec<bool> = query_scalar(
        "SELECT NOT EXISTS (
             SELECT FROM kelson_message.subscriptions s JOIN kelson_message.groups g ON g.id = s.grp
             WHERE (g.name, s.topic, s.version, s.kind, s.ordered)
                 = (r.name, r.topic, r.version, r.kind, r.ordered))
         FROM unnest($1::text[], $2::text[], $3::bigint[], $4::text[], $5::bool[])
              WITH ORDINALITY r(name, topic, version, kind, ordered, pos) ORDER BY pos",
    )
    .bind(&groups)
    .bind(&topics)
    .bind(&versions)
    .bind(&kinds)
    .bind(&ordered)
    .fetch_all(&mut *db)
    .await?;

    if changed.contains(&true) {
        // Let queued publishers through between attempts, before refreshing seen.
        query("SET LOCAL lock_timeout = '100ms'")
            .execute(&mut *db)
            .await?;
        loop {
            let mut point = db.begin().await?;
            let locks = routes
                .iter()
                .zip(&changed)
                .filter_map(|(r, &changed)| changed.then_some((r.topic, r.version)));
            match lock::topics(&mut point, locks, false).await {
                Err(e) if state(&e) == Some("55P03") => {
                    point.rollback().await?;
                    sleep(Duration::from_millis(10)).await;
                },
                Ok(()) => break point.commit().await?,
                Err(e) => return Err(e),
            }
        }

        query(AssertSqlSafe(format!(
            "SET LOCAL lock_timeout = {}",
            LOCK_WAIT.as_millis()
        )))
        .execute(&mut *db)
        .await?;
        query(
            "INSERT INTO kelson_message.groups(name)
             SELECT DISTINCT name COLLATE \"C\" FROM unnest($1::text[]) name
             ORDER BY 1 ON CONFLICT DO NOTHING",
        )
        .bind(&groups)
        .execute(&mut *db)
        .await?;
    }

    // Only locked routes can be created or change policy if the first read went stale.
    let written = query(
        "MERGE INTO kelson_message.subscriptions s USING (
             SELECT g.id, r.*
             FROM unnest($1::text[], $2::text[], $3::bigint[], $4::text[], $5::bool[], $6::bool[])
                  r(name, topic, version, kind, ordered, locked)
             JOIN kelson_message.groups g ON g.name = r.name) i
         ON (s.grp, s.topic, s.version) = (i.id, i.topic, i.version)
         WHEN MATCHED AND s.kind = i.kind AND (i.locked OR s.ordered = i.ordered)
              THEN UPDATE SET seen = $7, ordered = i.ordered
         WHEN NOT MATCHED AND i.locked THEN INSERT (grp, topic, version, kind, ordered, seen)
              VALUES (i.id, i.topic, i.version, i.kind, i.ordered, $7)",
    )
    .bind(groups)
    .bind(topics)
    .bind(versions)
    .bind(kinds)
    .bind(ordered)
    .bind(changed)
    .bind(now(db).await?)
    .execute(db)
    .await?;
    if written.rows_affected() != routes.len() as u64 {
        return Err(refused(
            "subscription changed or was registered for another message kind, \
             check the routes and restart",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests;
