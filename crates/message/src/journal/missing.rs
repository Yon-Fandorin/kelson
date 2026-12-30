//! Warns about stored subscriptions that have no matching local handler.

use std::collections::HashMap;
#[cfg(feature = "postgres")]
use std::time::Duration;

use tokio::time;
use tracing::warn;

use super::{Backend, Subscription};
use crate::{Result, dispatch::Dispatch};

impl Dispatch {
    pub async fn warn_missing(&self, store: &Backend) -> Result<()> {
        let started = time::Instant::now();
        let current: HashMap<_, _> = self
            .routes
            .iter()
            .map(|r| (Subscription::from(r.registration()), r.slots.kind))
            .collect();

        for (info, kind) in store.access(started).subscriptions().await? {
            let route = info.subscription;
            if current.get(&route) == Some(&kind) {
                continue;
            }

            #[cfg(feature = "postgres")]
            if matches!(store, Backend::Postgres(_)) {
                if info.oldest.is_some_and(|at| {
                    self.clock
                        .wall_time()
                        .duration_since(at)
                        .is_ok_and(|age| age > Duration::from_hours(1))
                }) {
                    warn!(
                        target: "kelson_message::journal::operations",
                        group = route.group, topic = route.topic, version = route.version,
                        pending = info.pending, oldest = ?info.oldest, seen = ?info.seen,
                        "deliveries older than an hour have no local handler, check other workers"
                    );
                }

                continue;
            }

            #[cfg(feature = "sqlite")]
            warn!(
                target: "kelson_message::journal::operations",
                group = route.group,
                topic = route.topic,
                version = route.version,
                pending = info.pending,
                oldest = ?info.oldest,
                seen = ?info.seen,
                "stored subscription has no handler, restore it or call remove_subscription to discard its pending deliveries"
            );
        }

        Ok(())
    }
}

#[cfg(all(test, feature = "postgres"))]
mod tests;
