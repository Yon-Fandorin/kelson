//! Reports telemetry errors at their configuration source and hides unverified header names.

use kelson_config::{Diagnostic, Settings};
use kelson_telemetry as telemetry;

use super::StartupError;

// A credential can be in the place of a header name, and no name has been validated yet. The
// origin and the line still locate the header.
pub fn hide_header_name(mut diagnostic: Diagnostic) -> Diagnostic {
    if diagnostic.key.starts_with("telemetry.otlp_headers.") {
        diagnostic.key = "telemetry.otlp_headers".to_owned();
    }

    diagnostic
}

// Reports a subscriber error under the relevant `[telemetry]` key when one is available.
pub fn startup_error(settings: &Settings, error: telemetry::Error) -> StartupError {
    let diagnose = |path: &[&str], reason: &'static str| {
        StartupError::Config(settings.diagnostic("telemetry", path, reason))
    };

    match error {
        telemetry::Error::InvalidLevel { .. } => diagnose(&["level"], "invalid log filter"),
        #[cfg(feature = "otlp")]
        telemetry::Error::InvalidOtlpEndpoint => diagnose(
            &["otlp"],
            "expected an HTTP or HTTPS URL without credentials, a query or a fragment",
        ),
        #[cfg(feature = "otlp")]
        telemetry::Error::OtlpGrpcUnavailable => {
            diagnose(&["otlp_protocol"], "enable the kelson otlp-grpc feature")
        },
        #[cfg(feature = "otlp")]
        telemetry::Error::OtlpGrpcPath => {
            diagnose(&["otlp"], "expected a gRPC address without a path")
        },
        #[cfg(feature = "otlp")]
        telemetry::Error::InvalidOtlpHeaderName => {
            diagnose(&["otlp_headers"], "invalid header name")
        },
        #[cfg(feature = "otlp")]
        telemetry::Error::InvalidOtlpHeaderValue { name } => {
            diagnose(&["otlp_headers", &name], "invalid header value")
        },
        #[cfg(feature = "otlp")]
        telemetry::Error::ReservedOtlpHeader { name } => diagnose(
            &["otlp_headers", &name],
            "the transport reserves this header, so it cannot be set",
        ),
        #[cfg(feature = "otlp")]
        telemetry::Error::OtlpEnvironment { variable } if variable.ends_with("_HEADERS") => {
            let mut diagnostic = settings.diagnostic(
                "telemetry",
                &["otlp_headers"],
                "remove this environment variable before starting OTLP and set headers here",
            );
            // The variable caused the conflict even if a file also supplied headers.
            variable.clone_into(&mut diagnostic.origin);
            diagnostic.line = None;

            StartupError::Config(diagnostic)
        },
        #[cfg(feature = "otlp")]
        telemetry::Error::InvalidSampleRatio => {
            diagnose(&["trace_sample_ratio"], "expected a fraction from 0 to 1")
        },
        other => StartupError::Telemetry(other),
    }
}

#[cfg(all(test, feature = "otlp"))]
mod tests;
