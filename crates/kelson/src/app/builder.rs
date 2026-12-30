use std::{fmt, panic::AssertUnwindSafe, time::Duration};

use kelson_config::{Config, validator::Validate};
use serde::de::DeserializeOwned;

use super::{
    context::Context,
    error::{RunError, TaskError},
    runtime::{Inputs, Service, start},
};
use crate::{
    ShutdownHandle,
    settings::{self, LogLayers, Registry},
    shutdown::Control,
    telemetry::tracing_subscriber::{Layer, Registry as SpanRegistry},
};

/// Builder that collects configuration inputs and sections for a single process-wide service.
#[must_use]
pub struct App {
    config: Config,
    registry: Registry,
    // Only startup calls the layers, and it consumes the app, so `App` stays unwind safe.
    layers: AssertUnwindSafe<LogLayers>,
    control: Control,
}

impl App {
    /// Creates an app that uses `name` as the default for `app.name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            config: settings::defaults(name.into()),
            registry: Registry::default(),
            layers: AssertUnwindSafe(Vec::new()),
            control: Control::new(),
        }
    }

    /// Applies `f` immediately to the current configuration builder.
    ///
    /// Each call passes its result to the next. Modify the supplied builder to
    /// keep the defaults for `app`, `telemetry` and `lifecycle`. Returning a new
    /// [`Config`] replaces those defaults and all previous inputs. The app loads
    /// the final builder once at startup after checking section registrations.
    ///
    /// # Panics
    ///
    /// A panic in `f` propagates to the caller immediately.
    pub fn configure(mut self, f: impl FnOnce(Config) -> Config) -> Self {
        self.config = f(self.config);

        self
    }

    /// Registers a required top-level section, read once at startup and exposed through
    /// [`Context::config`].
    /// The names `app`, `telemetry` and `lifecycle` are reserved. Registration of
    /// a blank name, duplicate name or duplicate type fails at startup.
    pub fn config_section<T: DeserializeOwned + Validate + Send + Sync + 'static>(
        mut self,
        name: impl Into<String>,
    ) -> Self {
        self.registry.register::<T>(name.into());

        self
    }

    /// Adds a `tracing-subscriber` layer to the subscriber that the app installs at startup.
    /// Later calls add more layers.
    ///
    /// Each layer filters for itself. `telemetry.level` applies to standard error and exported
    /// logs, not to added layers. [`telemetry::init_with`](crate::telemetry::init_with) lists
    /// what a layer must handle. The app does not flush a layer, so keep any flush guard until
    /// the run returns.
    ///
    /// ```no_run
    /// use std::{fs::File, sync::Arc};
    ///
    /// use kelson::{
    ///     App,
    ///     telemetry::tracing_subscriber::{Layer, filter::LevelFilter, fmt},
    /// };
    ///
    /// let file = Arc::new(File::create("shop.log")?);
    /// let layer = fmt::layer()
    ///     .json()
    ///     .with_writer(file)
    ///     .with_filter(LevelFilter::DEBUG);
    /// let app = App::new("shop").log_layer(layer);
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn log_layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<SpanRegistry> + Send + Sync + 'static,
    {
        self.layers.push(layer.boxed());

        self
    }

    /// Returns a handle that can request shutdown before or during the run.
    ///
    /// Get the handle before moving this app into a run future or HTTP builder.
    /// If a request arrives before the first poll, the run skips startup and returns success.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        self.control.handle.clone()
    }

    /// Limits the total wait from the first shutdown request through telemetry.
    ///
    /// The last call wins. By default only the individual stage limits apply.
    /// Zero allows only immediately available results. Cutting a wait short
    /// reports [`RunError::ShutdownDeadline`]. An unrepresentable deadline
    /// reports [`RunError::Clock`]. Blocking work can outlive the run.
    /// If the budget cuts short a wait for validation or installation,
    /// the supervisor reports the error even if cleanup finishes before
    /// the caller polls again.
    pub fn shutdown_budget(mut self, total: Duration) -> Self {
        self.control.total = Some(total);

        self
    }

    /// Waits for shutdown without starting a service task.
    ///
    /// # Errors
    ///
    /// Returns [`RunError`] for startup, signal or shutdown failures.
    ///
    /// # Panics
    ///
    /// Requires a Tokio runtime with I/O and time enabled.
    pub async fn run(self) -> Result<(), RunError> {
        self.start(None).await
    }

    /// Starts the main task after validation and global subscriber installation.
    /// The task owns a permit until it returns. Finish on [`Context::closed`].
    /// Returning early also starts shutdown. The app joins tasks started with
    /// [`Context::spawn`]. Join any other subtasks you start.
    /// After optional OTLP shutdown, the supervisor waits up to one second
    /// of real time for standard error. The total budget can shorten this
    /// wait. Write the last logs before the service task returns.
    ///
    /// If shutdown wins before admission opens, `run_with` can return `Ok(())`
    /// without calling `task`. For a one-shot command, check for a separate
    /// completion signal from the task.
    ///
    /// If shutdown is requested before the first poll, `run_with` drops the
    /// task without starting it and contains a panic from its destructor.
    /// If shutdown is requested later during startup, such a panic can surface
    /// as [`RunError::Join`].
    ///
    /// Dropping this future after the first poll asks the supervisor to shut
    /// down. Keep the runtime alive and await this future to observe cleanup.
    /// A second OS notification returns [`RunError::Forced`] immediately.
    /// Cleanup may still be running.
    ///
    /// # Errors
    ///
    /// Returns [`RunError`] for startup, task, signal or shutdown failures.
    /// After a drain timeout the task has up to one second to cancel
    /// cooperatively and one second to finish after abort. The remaining
    /// [`shutdown_budget`](Self::shutdown_budget) limits both waits.
    /// Blocking code can outlive them.
    ///
    /// # Panics
    ///
    /// Requires a Tokio runtime with I/O and time enabled.
    pub async fn run_with<F, Fut>(self, task: F) -> Result<(), RunError>
    where
        F: FnOnce(Context) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), TaskError>> + Send + 'static,
    {
        self.start(Some(Service::run(task))).await
    }

    /// Prepares a resource before opening admission and passes it by value to `run`.
    ///
    /// Both tasks share the validated settings and lifecycle. During preparation
    /// the service is still starting and holds no permit. Waiting for
    /// [`Handle::started`](kelson_lifecycle::Handle::started) in `prepare` would block startup.
    /// Once preparation succeeds, the supervisor decides whether to open admission. If it opens,
    /// it publishes readiness, acquires a permit and spawns the service task
    /// under the shutdown policy of [`Self::run_with`]. If the shutdown budget
    /// runs out, the supervisor can abort the task before it calls `run`.
    ///
    /// If shutdown is requested before that decision, the supervisor closes admission
    /// immediately, drops any prepared value and skips `run`. Use [`Context::closed`]
    /// for cooperative cleanup. [`Context::stopped`] waits until the supervisor
    /// finishes waiting for preparation. Resources must support cleanup on drop.
    ///
    /// From the first poll, the app catches panics that unwind when it discards
    /// unused callbacks or a prepared resource outside the tasks. If preparation
    /// fails or shutdown wins during preparation, the supervisor also catches
    /// panics when it releases its reference to the settings. It keeps earlier
    /// errors and continues telemetry cleanup within the remaining budget.
    ///
    /// # Errors
    ///
    /// Returns [`RunError`] for signal, startup, task or shutdown failures.
    /// Both callbacks run in separate tasks. Their errors become [`RunError::Task`]
    /// and panics or unexpected cancellations become [`RunError::Join`].
    /// If shutdown wins during preparation, the supervisor waits up to one
    /// second for preparation to finish and one more second after abort.
    /// [`Self::shutdown_budget`] limits both waits. The supervisor reports
    /// [`RunError::Unreaped`] if it cannot confirm termination.
    ///
    /// # Panics
    ///
    /// Requires a Tokio runtime with I/O and time enabled.
    /// Dropping this future without polling it can propagate a panic from
    /// the destructor of a value captured by either callback.
    pub async fn run_prepared<T, P, PF, R, RF>(self, prepare: P, run: R) -> Result<(), RunError>
    where
        T: Send + 'static,
        P: FnOnce(Context) -> PF + Send + 'static,
        PF: Future<Output = Result<T, TaskError>> + Send + 'static,
        R: FnOnce(Context, T) -> RF + Send + 'static,
        RF: Future<Output = Result<(), TaskError>> + Send + 'static,
    {
        self.start(Some(Service::prepare(prepare, run))).await
    }

    async fn start(self, service: Option<Service>) -> Result<(), RunError> {
        let inputs = Inputs {
            config: self.config,
            registry: self.registry,
            layers: self.layers.0,
        };

        start(self.control, inputs, service).await
    }
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App").finish_non_exhaustive()
    }
}
