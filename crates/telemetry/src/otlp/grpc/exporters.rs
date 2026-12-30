//! Reports and bounds the exports of the SDK's gRPC exporters.

use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use opentelemetry_otlp::{
    LogExporter, MetricExporter, SpanExporter, WithExportConfig, WithTonicConfig,
};
use opentelemetry_sdk::{
    Resource,
    error::{OTelSdkError, OTelSdkResult},
    logs::{self, LogBatch},
    metrics::{Temporality, data::ResourceMetrics, exporter::PushMetricExporter},
    trace::{self, SpanData},
};
use reqwest::header::HeaderMap;
use tokio::time::Instant;
use tonic::metadata::MetadataMap;

use super::driver::Driver;
use crate::{
    Error,
    error::otlp_setup,
    otlp::{outage::Outage, timeout::EXPORT_TIMEOUT},
    subscriber::DIAGNOSTICS,
};

// The interceptor runs before connecting, so allow time for both connection and request.
const ATTEMPT_TIMEOUT: Duration = EXPORT_TIMEOUT.saturating_mul(2);

// The exporters of the three signals.
type Exporters = (
    Reported<SpanExporter>,
    Reported<LogExporter>,
    Reported<MetricExporter>,
);

// Reports the first failed export and the next success for one signal.
#[derive(Debug)]
pub struct Reported<E> {
    exporter: E,
    signal: &'static str,
    outage: Outage,
    // Each signal has one SDK worker. Its interceptor runs once per attempt, including retries.
    deadline: Arc<Mutex<Instant>>,
    driver: Arc<Driver>,
}

pub fn exporters(endpoint: &str, headers: &HeaderMap) -> Result<Exporters, Error> {
    let driver = Arc::new(Driver::start().map_err(|source| otlp_setup("gRPC runtime", source))?);
    let metadata = MetadataMap::from_headers(headers.clone());

    // Each exporter has a distinct builder type, and a channel of its own. A channel gives the
    // error of a failed connection attempt to one waiting request and connects again for the
    // next, so signals that shared one would wait through each other's attempts.
    macro_rules! exporter {
        ($builder:ty, $signal:literal) => {{
            let deadline = Arc::new(Mutex::new(Instant::now()));
            let attempt = Arc::clone(&deadline);
            Reported {
                exporter: <$builder>::builder()
                    .with_tonic()
                    .with_channel(
                        driver
                            .connect(endpoint)
                            .map_err(|source| otlp_setup("gRPC channel", source))?,
                    )
                    .with_metadata(metadata.clone())
                    .with_interceptor(move |request| {
                        *attempt.lock().unwrap_or_else(PoisonError::into_inner) =
                            Instant::now() + ATTEMPT_TIMEOUT;

                        Ok(request)
                    })
                    // The SDK stops retrying after this long.
                    .with_timeout(EXPORT_TIMEOUT)
                    .build()
                    .map_err(|source| otlp_setup($signal, source))?,
                signal: $signal,
                outage: Outage::default(),
                deadline,
                driver: Arc::clone(&driver),
            }
        }};
    }

    Ok((
        exporter!(SpanExporter, "traces"),
        exporter!(LogExporter, "logs"),
        exporter!(MetricExporter, "metrics"),
    ))
}

impl<E> Reported<E> {
    // Tonic stops its timer at the response headers. Cover the message and trailers too,
    // without cutting short a retry that the SDK started within its budget.
    async fn send(&self, export: impl Future<Output = OTelSdkResult>) -> OTelSdkResult {
        let mut export = pin!(export);
        let mut deadline = Instant::now() + ATTEMPT_TIMEOUT;
        loop {
            if let Ok(result) = self.driver.timeout_at(deadline, &mut export).await {
                return result;
            }

            deadline = *self.deadline.lock().unwrap_or_else(PoisonError::into_inner);
            if deadline <= Instant::now() {
                return Err(OTelSdkError::InternalFailure(format!(
                    "gRPC code: DeadlineExceeded after {ATTEMPT_TIMEOUT:?}"
                )));
            }
        }
    }

    async fn report(&self, export: impl Future<Output = OTelSdkResult>) -> OTelSdkResult {
        let result = self.send(export).await;
        if !self.outage.changes(result.is_err()) {
            return result;
        }

        match &result {
            // The SDK's text has the gRPC code and local causes, not the status message. It
            // can hold the reason that a server sends when it closes the connection.
            Err(error) => tracing::warn!(
                target: DIAGNOSTICS,
                signal = self.signal,
                %error,
                "OTLP gRPC export failed"
            ),
            Ok(()) => tracing::info!(
                target: DIAGNOSTICS,
                signal = self.signal,
                "OTLP gRPC export recovered"
            ),
        }

        result
    }
}

impl trace::SpanExporter for Reported<SpanExporter> {
    fn export(&self, batch: Vec<SpanData>) -> impl Future<Output = OTelSdkResult> + Send {
        self.report(self.exporter.export(batch))
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.exporter.shutdown_with_timeout(timeout)
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.exporter.force_flush()
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.exporter.set_resource(resource);
    }
}

impl logs::LogExporter for Reported<LogExporter> {
    fn export(&self, batch: LogBatch<'_>) -> impl Future<Output = OTelSdkResult> + Send {
        self.report(self.exporter.export(batch))
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.exporter.shutdown_with_timeout(timeout)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.exporter.set_resource(resource);
    }
}

impl PushMetricExporter for Reported<MetricExporter> {
    fn export(&self, metrics: &ResourceMetrics) -> impl Future<Output = OTelSdkResult> + Send {
        self.report(self.exporter.export(metrics))
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.exporter.force_flush()
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.exporter.shutdown_with_timeout(timeout)
    }

    fn temporality(&self) -> Temporality {
        self.exporter.temporality()
    }
}
