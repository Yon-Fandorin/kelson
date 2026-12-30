#![cfg_attr(docsrs, feature(doc_cfg))]

//! Assemble one application per process on a Tokio runtime with I/O and time enabled.
//!
//! ```no_run
//! use kelson::{App, RunError};
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), RunError> {
//!     match App::new("shop").run().await {
//!         Err(RunError::Forced) => std::process::exit(130),
//!         other => other,
//!     }
//! }
//! ```
//!
//! The first SIGTERM or SIGINT (Ctrl+C or Ctrl+Break on Windows) starts shutdown.
//! Handle [`RunError::Forced`] at the executable boundary to exit immediately on a
//! second notification. Returning from `main` can still wait for blocking work.
//! The OS may coalesce signals. Tokio's signal handling and
//! the global tracing subscriber can outlive the run. Restart in a fresh process.
//!
//! Use [`App::shutdown_handle`] to request shutdown from another task or thread.
//! With paused time, enter the app's Tokio runtime on the requesting thread
//! before calling [`ShutdownHandle::request_shutdown`].
//! [`App::shutdown_budget`] limits the total wait from the first request.
//! Only OS notifications count toward [`RunError::Forced`].
//!
//! Enable `i18n` to translate texts with `kelson::i18n::texts!`, and with `http`, to translate
//! the errors of requests with `Http::texts`.
//!
//! Enable `http` to serve an axum router with `App::http`. Configure the
//! listener with `listen.http`, for example `127.0.0.1:8080`.
//! Use [`App::run_prepared`] to bind a listener before admission opens
//! and pass the same socket to the service task.
//! The `websocket` feature enables `http` and adds `http::websocket::Upgrade`.
//! Its callback receives a text WebSocket and a lifecycle handle.
//!
//! Enable `otlp` for `telemetry.otlp` and `Context::meter`. The `otlp-grpc`
//! feature enables `otlp` and adds gRPC transport.
//!
//! With `telemetry.otlp` configured, the app installs OpenTelemetry's global tracer and meter
//! providers before it starts your tasks, so what libraries record through them is exported
//! too. It replaces providers installed before the run. It also sets a global propagator for
//! W3C Trace Context and Baggage, unless you set one that names header fields before. Take
//! tracers and meters from the global inside the tasks, and see
//! `telemetry::Handle::install_global` for the rest.
//!
//! [`App::config_section`] uses the input and validation rules of [`config`].
//! Use [`App::configure`] to choose inputs before startup. For example, a child
//! process can ignore TOML files in its working directory and keep the environment.
//!
//! ```
//! use kelson::{App, config::Config};
//!
//! let app = App::new("child").configure(Config::without_files);
//! ```
//!
//! Enable `yaml` or `json` to read a settings file in that format, as in
//! `.configure(|config| config.file("app.yaml"))`.
//!
//! The app also reads `RUST_LOG`, as the environment value of `telemetry.level`. It ranks above
//! defaults and the settings files, and below overrides and the settings variable of
//! `telemetry.level`, which is `KELSON__TELEMETRY__LEVEL` unless [`config::Config::name`]
//! renames it. [`config::Config::environment`] replaces it along with the other variables.
//! An empty `RUST_LOG` counts as unset. If [`telemetry::Config::level`] rejects a nonempty
//! value, the app logs a warning and keeps the configured level.

// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod app;
mod settings;
mod shutdown;

pub use kelson_config as config;
#[cfg(feature = "http")]
pub use kelson_http as http;
#[cfg(feature = "i18n")]
pub use kelson_i18n as i18n;
pub use kelson_lifecycle as lifecycle;
pub use kelson_telemetry as telemetry;

#[cfg(feature = "http")]
pub use self::app::HttpApp;
pub use self::{
    app::{App, Context, RunError, TaskError, UnregisteredConfig},
    settings::StartupError,
    shutdown::ShutdownHandle,
};
