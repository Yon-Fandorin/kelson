//! Keeps exporter diagnostics and transport activity out of exported telemetry.

use opentelemetry::Context;
use tracing::Metadata;

use crate::subscriber::DIAGNOSTICS;

pub fn exportable(metadata: &Metadata<'_>) -> bool {
    // SDK workers suppress their own telemetry. The HTTP client's runtime
    // also emits events on threads outside that scope. SDK diagnostics
    // can use Cargo package names instead of Rust module names.
    let target = metadata.target();
    let root = target.split("::").next().unwrap_or_default();

    !Context::is_current_telemetry_suppressed()
        && target != DIAGNOSTICS
        && !matches!(
            root,
            "opentelemetry"
                | "opentelemetry_sdk"
                | "opentelemetry_otlp"
                | "opentelemetry-otlp"
                | "opentelemetry_http"
                | "opentelemetry-http"
                | "opentelemetry_appender_tracing"
                | "opentelemetry-appender-tracing"
                | "tracing_opentelemetry"
                | "tracing-opentelemetry"
                | "reqwest"
                | "hyper"
                | "hyper_util"
                | "hyper-util"
                | "h2"
                | "rustls"
                | "rustls_platform_verifier"
                | "rustls-platform-verifier"
                | "want"
                | "tokio"
                | "mio"
        )
}
