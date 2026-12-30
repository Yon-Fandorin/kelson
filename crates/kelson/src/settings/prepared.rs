//! Installs telemetry after startup has checked for shutdown.

use kelson_config::Settings;
use kelson_telemetry::{
    self as telemetry,
    tracing_subscriber::{Layer, Registry as SpanRegistry},
};

use super::{StartupError, diagnostics::startup_error, registry::State, rust_log::RustLog};

// `telemetry::init_with` takes this list, and each layer in it filters for itself.
pub type LogLayers = Vec<Box<dyn Layer<SpanRegistry> + Send + Sync>>;

pub struct Prepared {
    state: State,
    settings: Settings,
    telemetry: telemetry::Config,
    rust_log: RustLog,
}

impl Prepared {
    pub fn new(
        state: State,
        settings: Settings,
        telemetry: telemetry::Config,
        rust_log: RustLog,
    ) -> Self {
        Self {
            state,
            settings,
            telemetry,
            rust_log,
        }
    }

    pub fn install(self, layers: LogLayers) -> Result<(State, telemetry::Handle), StartupError> {
        let handle = telemetry::init_with(self.telemetry, layers)
            .map_err(|error| startup_error(&self.settings, error))?;
        // What libraries record through OpenTelemetry's globals reaches the collector too.
        // Without a collector this leaves the globals alone.
        #[cfg(feature = "otlp")]
        handle.install_global();
        self.rust_log.report();

        Ok((self.state, handle))
    }
}
