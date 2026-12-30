//! Tracks active leases, renews them and signals the ones that are lost.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::Duration,
};

use sqlx::{PgConnection, PgPool, postgres::PgBindIterExt, query_as};
use tokio::{
    sync::Notify,
    time::{Instant, interval_at, timeout_at},
};

#[cfg(test)]
use super::tests::support::timed;
use super::{
    store::Database,
    write::{Policy, write},
};
#[cfg(test)]
use crate::tests::Time;
use crate::{
    Result,
    store::{Lease, LeaseSignals},
};

pub const PERIOD: Duration = Duration::from_secs(20);
pub const TTL: Duration = Duration::from_secs(60);

pub struct Active {
    pub signals: Arc<LeaseSignals>,
    pub until: Instant,
}

#[derive(Default)]
pub struct Shared {
    held: Mutex<HashMap<Lease, Active>>,
    pub after: Mutex<(i64, i64)>,
    pub changed: Notify,
    pub wall: OnceLock<Arc<dyn crate::Clock>>,
    #[cfg(test)]
    pub clock: OnceLock<Time>,
}

impl Shared {
    pub async fn write<'a, I: ?Sized, T>(
        &self,
        pool: impl Fn() -> &'a PgPool,
        policy: Policy,
        input: &I,
        op: impl AsyncFn(&mut PgConnection, &I) -> Result<T>,
    ) -> Result<T> {
        #[cfg(test)]
        if let Some(time) = self.clock.get() {
            return write(pool, policy, &(time, input, op), timed).await;
        }

        write(pool, policy, input, op).await
    }

    pub fn held(&self) -> MutexGuard<'_, HashMap<Lease, Active>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub async fn maintain(store: &Database, shared: &Shared) {
    let mut timer = interval_at(Instant::now() + PERIOD, PERIOD);
    loop {
        let first_deadline = || shared.held().values().map(|a| a.until).min();
        let wake = first_deadline().unwrap_or_else(|| Instant::now() + TTL);
        if timeout_at(wake, timer.tick()).await.is_ok()
            && let Some(until) = first_deadline()
            && let Ok(Err(error)) = timeout_at(until, renew(store, shared)).await
        {
            tracing::warn!(%error, "could not renew journal leases");
        }

        shared.held().retain(|_, active| {
            if Instant::now() >= active.until {
                active.signals.lost.cancel();
                shared.changed.notify_one();
                return false;
            }

            true
        });
    }
}

pub async fn renew(store: &Database, shared: &Shared) -> Result<()> {
    let keys: Vec<_> = shared.held().keys().cloned().collect();
    if keys.is_empty() {
        return Ok(());
    }

    let start = Instant::now();
    let rows = shared
        .write(
            || store.worker(),
            Policy::Worker(None),
            keys.as_slice(),
            extend,
        )
        .await?;

    let mut held = shared.held();
    for (i, cancel, live) in rows {
        let k = &keys[i as usize - 1];
        let Some(active) = held.get_mut(k) else {
            continue;
        };

        if let Some(cancel) = cancel {
            active.until = start + TTL;
            if cancel {
                active.signals.cancel.cancel();
            }
        } else if !live {
            active.signals.lost.cancel();
            shared.changed.notify_one();
            held.remove(k);
        }

        // A skipped row still visible as live keeps its last confirmed deadline.
    }

    Ok(())
}

async fn extend(db: &mut PgConnection, keys: &[Lease]) -> Result<Vec<(i64, Option<bool>, bool)>> {
    let rows = query_as(
        "WITH wanted AS MATERIALIZED (
            SELECT g.id AS grp,w.seq,w.run,w.i FROM unnest($1::text[],$2::bigint[],$3::bigint[])
            WITH ORDINALITY w(name,seq,run,i) JOIN kelson_message.groups g ON g.name=w.name
         ), picked AS MATERIALIZED (
            SELECT d.grp,d.seq,d.run FROM kelson_message.deliveries d JOIN wanted USING(grp,seq,run)
            WHERE d.lease_until>clock_timestamp()
            ORDER BY d.grp,d.seq FOR NO KEY UPDATE OF d SKIP LOCKED
         ), renewed AS (
            UPDATE kelson_message.deliveries d
            SET lease_until=clock_timestamp()+make_interval(secs => $4)
            FROM picked p WHERE (d.grp,d.seq,d.run)=(p.grp,p.seq,p.run)
            AND d.lease_until>clock_timestamp() RETURNING d.grp,d.seq,d.run,d.cancel
         )
         SELECT w.i,r.cancel,coalesce(d.lease_until>clock_timestamp(),false)
         FROM wanted w LEFT JOIN renewed r USING(grp,seq,run)
         LEFT JOIN kelson_message.deliveries d USING(grp,seq,run)",
    )
    .bind(keys.iter().map(|k| k.group.as_str()).bind_iter())
    .bind(keys.iter().map(|k| k.seq as i64).bind_iter())
    .bind(keys.iter().map(|k| k.run as i64).bind_iter())
    .bind(TTL.as_secs_f64())
    .fetch_all(db)
    .await?;

    Ok(rows)
}
