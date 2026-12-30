//! Controls the installed subscriber and its exporters.

use std::{fmt, sync::Arc, time::Duration};

#[cfg(feature = "otlp")]
use opentelemetry::metrics::Meter;

#[cfg(feature = "otlp")]
use crate::otlp::Providers;
#[cfg(doc)]
use crate::{Config, init_with};
use crate::{
    Error,
    subscriber::{Filter, Stderr},
};

/// Handle that controls the log filter, standard error flushing and optional OTLP export.
/// Dropping every handle leaves logging active.
#[derive(Clone)]
pub struct Handle {
    filter: Arc<Filter>,
    stderr: Stderr,
    #[cfg(feature = "otlp")]
    providers: Option<Arc<Providers>>,
}

pub fn create_handle(
    filter: Arc<Filter>,
    stderr: Stderr,
    #[cfg(feature = "otlp")] providers: Option<Arc<Providers>>,
) -> Handle {
    Handle {
        filter,
        stderr,
        #[cfg(feature = "otlp")]
        providers,
    }
}

impl Handle {
    /// Replaces the entire filter using the syntax of [`Config::level`].
    /// All clones control the same subscriber. Each event sees one complete filter.
    /// Layers that [`init_with`] added keep their own filters.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidLevel`] without changing the filter if any directive is invalid.
    pub fn set_level(&self, level: &str) -> Result<(), Error> {
        self.filter.replace(level)
    }

    /// Gets a meter for an instrumentation scope. Returns `None` when OTLP
    /// is absent or shutdown has begun.
    #[cfg(feature = "otlp")]
    pub fn meter(&self, name: &'static str) -> Option<Meter> {
        self.providers.as_ref()?.meter(name)
    }

    /// Makes OpenTelemetry's global tracer and meter providers send to the collector, so
    /// that what libraries record through
    /// [`opentelemetry::global`](crate::opentelemetry::global) is exported too. Does nothing
    /// when OTLP is absent or shutdown has begun.
    ///
    /// Call it before those libraries start. A tracer, meter or instrument that a library took
    /// from a global earlier keeps the provider of that time, which records nothing by default.
    /// Only libraries built on the same `opentelemetry` release line as
    /// [`opentelemetry`](crate::opentelemetry) share these globals.
    ///
    /// This replaces providers that the application installed before, because OpenTelemetry
    /// does not say whether one is installed. To keep your own, install them after this call.
    ///
    /// Global spans follow the sampling ratio of the collector settings, and they nest with
    /// entered `tracing` spans in both directions. [`Config::level`] does not filter them.
    /// [`Self::shutdown`] sends what is pending and stops the export. The global providers
    /// stay installed and export nothing more.
    ///
    /// This also sets the global propagator to W3C Trace Context and Baggage, so a library that
    /// injects trace headers through `opentelemetry::global` continues the trace. It sends the
    /// current baggage too, including what an incoming request brought. A propagator that the
    /// application set before this call stays, unless it names no header fields, as the default
    /// does. To send trace context only, or no headers, set another propagator after this call.
    ///
    /// ```no_run
    /// # #[cfg(feature = "otlp")]
    /// # fn run() -> Result<(), kelson_telemetry::Error> {
    /// use kelson_telemetry::{Config, OtlpConfig, init, opentelemetry::global};
    ///
    /// let collector = OtlpConfig::new("shop", "http://localhost:4318");
    /// let handle = init(Config::default().otlp(collector))?;
    /// handle.install_global();
    ///
    /// // A library records through the global providers.
    /// let charges = global::meter("payments").u64_counter("payments.charges").build();
    /// charges.add(1, &[]);
    /// # handle.shutdown()
    /// # }
    /// ```
    #[cfg(feature = "otlp")]
    pub fn install_global(&self) {
        if let Some(providers) = &self.providers {
            providers.install_global();
        }
    }

    /// Finishes pending exports after workers have drained and spans have closed.
    /// This blocks for up to ten seconds. Use `spawn_blocking` in Tokio.
    /// All clones share one shutdown and its result. Standard error remains
    /// active. Requires the `otlp` feature and succeeds immediately if the
    /// service has no collector configured.
    ///
    /// # Errors
    ///
    /// Returns an error if a provider reports failure or the deadline expires.
    /// Work may outlive a timeout. Success does not guarantee collector storage.
    /// Only metrics report a failed final export through this result. For traces
    /// and logs, check the warnings on `kelson::telemetry::export`.
    /// If the OS cannot start a shutdown thread, shutdown reports an error and
    /// the affected provider may keep running, including periodic metric
    /// callbacks and exports.
    #[cfg(feature = "otlp")]
    pub fn shutdown(&self) -> Result<(), Error> {
        self.providers
            .as_ref()
            .map_or(Ok(()), |providers| providers.shutdown())
    }

    /// Waits up to `timeout` for the writer thread to try to write the events
    /// ahead of this request in the queue and then flush standard error.
    /// A `true` result does not guarantee delivery. The writer does not
    /// report write failures. The queue holds up to 1024 events. When it
    /// fills, the subscriber drops the standard error copy of each new event.
    ///
    /// Returns `false` immediately without queuing a request if `timeout` is
    /// zero, the queue is full or the writer has stopped. If the wait times
    /// out, this returns `false` without cancelling the queued request.
    ///
    /// Call this before the process exits to give the writer time to finish.
    /// This blocks the calling thread. Use `spawn_blocking` in Tokio.
    pub fn flush_stderr(&self, timeout: Duration) -> bool {
        self.stderr.flush(timeout)
    }
}

impl fmt::Debug for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Handle").finish_non_exhaustive()
    }
}
