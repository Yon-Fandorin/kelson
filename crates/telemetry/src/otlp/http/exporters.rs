//! Builds the HTTP client and one exporter for each OTLP signal.

use opentelemetry_otlp::{
    LogExporter, MetricExporter, Protocol, SpanExporter, WithExportConfig, WithHttpConfig,
};
use reqwest::{blocking::Client, header::HeaderMap, redirect::Policy};

use super::transport::Transport;
use crate::{Error, error::otlp_setup, otlp::timeout::EXPORT_TIMEOUT};

pub fn exporters(
    base: &str,
    headers: &HeaderMap,
) -> Result<(SpanExporter, LogExporter, MetricExporter), Error> {
    let mut client = Client::builder()
        .tls_backend_rustls()
        // Resolver logs on the client's runtime can trigger another export.
        .no_hickory_dns()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(EXPORT_TIMEOUT);
    if base.starts_with("http://") {
        // Without redirects or proxies, plain HTTP never needs the platform's root certificates.
        client = client.tls_certs_only([]);
    }

    let client = client
        .build()
        .map_err(|source| otlp_setup("HTTP client", source))?;

    // Each exporter has a distinct builder type. Finish all fallible setup
    // before starting any batch workers.
    macro_rules! exporter {
        ($builder:ty, $signal:literal) => {
            <$builder>::builder()
                .with_http()
                .with_protocol(Protocol::HttpBinary)
                .with_endpoint(format!("{base}/v1/{}", $signal))
                .with_timeout(EXPORT_TIMEOUT)
                .with_http_client(Transport::new(client.clone(), headers.clone(), $signal))
                .build()
                .map_err(|source| otlp_setup($signal, source))?
        };
    }

    let trace_exporter = exporter!(SpanExporter, "traces");
    let log_exporter = exporter!(LogExporter, "logs");
    let metric_exporter = exporter!(MetricExporter, "metrics");

    Ok((trace_exporter, log_exporter, metric_exporter))
}
