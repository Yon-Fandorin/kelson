use std::{any, fmt, pin::Pin, sync::Arc};

use kelson_config::Diagnostic;
use kelson_lifecycle::Handle;
#[cfg(feature = "otlp")]
use kelson_telemetry::opentelemetry::metrics::Meter;
use thiserror::Error;
use tokio::sync::mpsc;

use super::error::TaskError;
#[cfg(feature = "otlp")]
use crate::telemetry;
use crate::{ShutdownHandle, settings::State};

/// Preparation and service tasks use this context to access validated settings and admission state.
pub struct Context(Parts);

// The supervisor shares these values with both preparation and service tasks.
#[derive(Clone)]
pub struct Parts {
    pub state: Arc<State>,
    pub handle: Handle,
    pub stop: ShutdownHandle,
    pub background: mpsc::UnboundedSender<Background>,
    #[cfg(feature = "otlp")]
    pub telemetry: telemetry::Handle,
}

pub type Background = (
    String,
    Pin<Box<dyn Future<Output = Result<(), TaskError>> + Send>>,
);

impl Parts {
    pub fn into_context(self) -> Context {
        Context(self)
    }
}

impl Context {
    /// Starts a named background task during preparation or service.
    ///
    /// Success ends only this task. On error or panic the app logs the task name
    /// and failure, starts shutdown and returns the failure from the run.
    /// The log includes the sources of the error, which can contain values from
    /// database errors or failed validation.
    ///
    /// Once shutdown has been requested, including after the run, this drops
    /// the future without polling it and logs a warning. That also applies during the
    /// shutdown delay, while admission is still open.
    ///
    /// The app waits for background tasks under the same shutdown limits as
    /// the main task. A loop should also wait for [`Self::closed`] so it can
    /// finish before the deadline. A cloned lifecycle handle has the same signal.
    /// If preparation fails or is interrupted, tasks have one second to finish before
    /// the app aborts them and reports an error.
    ///
    /// ```no_run
    /// # async fn start(cx: kelson::Context) {
    /// let handle = cx.lifecycle().clone();
    /// cx.spawn("heartbeat", async move {
    ///     let mut ticks = tokio::time::interval(std::time::Duration::from_secs(30));
    ///     loop {
    ///         tokio::select! {
    ///             () = handle.closed() => return Ok::<_, kelson::TaskError>(()),
    ///             _ = ticks.tick() => tracing::info!("still running"),
    ///         }
    ///     }
    /// });
    /// # }
    /// ```
    pub fn spawn<E: Into<TaskError>>(
        &self,
        name: impl Into<String>,
        task: impl Future<Output = Result<(), E>> + Send + 'static,
    ) {
        let mut name = name.into();
        if self.0.stop.requested_at().is_none() {
            let task = async move { task.await.map_err(Into::into) };
            let Err(mpsc::error::SendError((rejected, _))) =
                self.0.background.send((name, Box::pin(task)))
            else {
                return;
            };

            name = rejected;
        }

        tracing::warn!(target: "kelson::app", task = %name, "dropped a background task: shutdown was requested");
    }

    /// Returns the effective `app.name`.
    pub fn name(&self) -> &str {
        &self.0.state.name
    }

    /// Returns the validated section that
    /// [`App::config_section`](crate::App::config_section) registered for `T`.
    ///
    /// # Errors
    ///
    /// Returns [`UnregisteredConfig`] if no section was registered for `T`.
    pub fn config<T: Send + Sync + 'static>(&self) -> Result<&T, UnregisteredConfig> {
        self.0
            .state
            .get()
            .ok_or_else(|| UnregisteredConfig(any::type_name::<T>()))
    }

    /// Returns warnings for unknown sections and paths that section decoders report as
    /// ignored, even when log output is disabled.
    pub fn warnings(&self) -> &[Diagnostic] {
        &self.0.state.warnings
    }

    /// Returns the lifecycle handle, for checking readiness or trying to admit additional work
    /// during the shutdown delay.
    pub fn lifecycle(&self) -> &Handle {
        &self.0.handle
    }

    /// Returns a meter for an instrumentation scope so services can register
    /// their own metrics. Returns `None` when `telemetry.otlp` is not configured
    /// or after telemetry shutdown has started.
    #[cfg(feature = "otlp")]
    pub fn meter(&self, name: &'static str) -> Option<Meter> {
        self.0.telemetry.meter(name)
    }

    /// Waits until the shutdown delay ends and admission closes.
    pub async fn closed(&self) {
        self.0.handle.closed().await;
    }

    /// Waits for the controller to stop. A service task that is still running should
    /// then cancel outstanding work. Keeping this context after the task returns does
    /// not keep its permit alive.
    pub async fn stopped(&self) {
        self.0.handle.stopped().await;
    }
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("phase", &self.0.handle.phase())
            .finish_non_exhaustive()
    }
}

/// Failure of [`Context::config`] for a type without a registered section.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("no configuration section is registered for {0}")]
pub struct UnregisteredConfig(&'static str);
