use kelson_config::Diagnostic;
use kelson_telemetry as telemetry;
use thiserror::Error;

/// Failure before the service becomes ready.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StartupError {
    /// A section name is blank or reserved, or a name or type occurs twice.
    #[error("invalid or duplicate configuration registration for {0:?}")]
    Registration(String),

    /// A configuration source or field is invalid.
    #[error(transparent)]
    Config(#[from] Diagnostic),

    /// The subscriber could not be installed.
    #[error(transparent)]
    Telemetry(#[from] telemetry::Error),
}
