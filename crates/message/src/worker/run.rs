//! Starts the scheduler and waits for its outstanding writes during shutdown.

use std::{fmt, future::pending, time::Duration};

use tokio_util::sync::CancellationToken;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
use super::maintenance::maintain;
use super::{drive::drive, settings::Settings};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use crate::Retention;
use crate::{Error, Kind, Result};

/// A scheduler for both queues with a shared concurrency limit.
/// Build one with `app.worker().await?.concurrency(8)`.
#[must_use]
pub struct Worker {
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    retention: Retention,
    settings: Settings,
}

impl Settings {
    pub fn into_worker(self) -> Worker {
        Worker {
            #[cfg(any(feature = "sqlite", feature = "postgres"))]
            retention: Retention::default(),
            settings: self,
        }
    }
}

impl fmt::Debug for Worker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Worker")
            .field("limit", &self.settings.limit)
            .field("poll_interval", &self.settings.poll_interval)
            .finish_non_exhaustive()
    }
}

impl Worker {
    /// Sets a shared handler limit, as in `worker.concurrency(8)`.
    /// By default only the per-route limits apply.
    pub fn concurrency(mut self, limit: usize) -> Self {
        self.settings.limit = limit;

        self
    }

    /// Sets the fallback wake interval with `worker.poll_interval(Duration::from_secs(2))`.
    /// It defaults to one second.
    pub fn poll_interval(mut self, interval: Duration) -> Self {
        self.settings.poll_interval = interval;

        self
    }

    /// Changes journal cleanup ages, for example `worker.retention(Retention::new(day, month))`.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub fn retention(mut self, retention: Retention) -> Self {
        self.retention = retention;

        self
    }

    /// Runs until admission closes, as in `worker.run().await?`.
    /// With a lifecycle, the worker waits for `service.mark_ready()`. Request shutdown and
    /// wait for running handlers to finish. Unstarted memory jobs disappear on exit, so
    /// keep follow-ups durable if they must survive. Without a lifecycle this runs indefinitely.
    ///
    /// On shutdown a PostgreSQL worker stops waiting for claims and handoffs from memory
    /// after five seconds without progress. It waits through the last confirmed lease
    /// deadline. Only renewals for running handlers can extend that deadline. The worker
    /// then allows up to five seconds to join aborted tasks and return leases. Another
    /// worker can recover unfinished deliveries when their leases expire.
    ///
    /// Set an overall shutdown deadline in the application. A handler can keep running
    /// as long as its lease is renewed.
    ///
    /// # Errors
    ///
    /// Returns an error for a zero limit or interval, concurrent execution or a store failure.
    ///
    /// # Panics
    ///
    /// Spawning handlers or polling timers requires a Tokio runtime with time enabled.
    pub async fn run(&self) -> Result<()> {
        if self.settings.poll_interval.is_zero() || self.settings.limit == 0 {
            return Err(Error::from_kind(Kind::InvalidArgument)
                .context("set concurrency and poll_interval to positive values"));
        }

        let service = self.settings.dispatch.lifecycle.as_ref();
        if let Some(handle) = service {
            handle.started().await;
        }

        let _permit = if let Some(handle) = service {
            let Some(permit) = handle.try_admit() else {
                return Ok(());
            };

            Some(permit)
        } else {
            None
        };

        let stop = CancellationToken::new();
        let running = drive(&self.settings, Some(&stop));
        tokio::pin!(running);
        tokio::select! {
            biased;
            result = &mut running => { result?; }
            result = self.maintenance() => {
                stop.cancel();
                running.await?;
                result?;
            }
        }

        Ok(())
    }

    async fn maintenance(&self) -> Result<()> {
        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        maintain(&self.settings, self.retention).await?;

        pending().await
    }
}
