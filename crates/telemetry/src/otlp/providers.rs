//! Builds the providers of the three OTLP signals and the layers and metrics that feed them.

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use opentelemetry::{
    metrics::{Meter, MeterProvider},
    trace::TracerProvider,
};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_sdk::{
    Resource,
    logs::{LogExporter, SdkLoggerProvider},
    metrics::{SdkMeterProvider, exporter::PushMetricExporter},
    trace::{Sampler, SdkTracerProvider, SpanExporter},
};
use tracing::{Event, Metadata};
use tracing_opentelemetry::OpenTelemetryLayer;
use tracing_subscriber::{Layer, Registry, filter::dynamic_filter_fn};

#[cfg(feature = "otlp-grpc")]
use super::grpc;
use super::{
    OtlpProtocol, ValidatedOtlp, environment,
    export_filter::exportable,
    global, http,
    meters::Meters,
    response_metrics::ResponseMetrics,
    shutdown::{ShutdownFailure, stop_workers},
};
use crate::{Error, error::otlp_setup};

pub struct Providers {
    traces: SdkTracerProvider,
    logs: SdkLoggerProvider,
    meters: Meters,
    responses: ResponseMetrics,
    closing: AtomicBool,
    result: OnceLock<Result<(), ShutdownFailure>>,
}

impl Providers {
    pub fn new(settings: ValidatedOtlp) -> Result<Self, Error> {
        let ValidatedOtlp {
            service,
            endpoint,
            protocol,
            headers,
            ratio,
            ..
        } = settings;
        environment::check()?;

        match protocol {
            OtlpProtocol::HttpProtobuf => {
                let (traces, logs, metrics) = http::exporters(&endpoint, &headers)?;

                Self::with_exporters(service, ratio, traces, logs, metrics)
            },
            #[cfg(feature = "otlp-grpc")]
            OtlpProtocol::Grpc => {
                let (traces, logs, metrics) = grpc::exporters(&endpoint, &headers)?;

                Self::with_exporters(service, ratio, traces, logs, metrics)
            },
            #[cfg(not(feature = "otlp-grpc"))]
            OtlpProtocol::Grpc => Err(Error::OtlpGrpcUnavailable),
        }
    }

    fn with_exporters(
        service: String,
        ratio: f64,
        trace_exporter: impl SpanExporter + 'static,
        log_exporter: impl LogExporter + 'static,
        metric_exporter: impl PushMetricExporter,
    ) -> Result<Self, Error> {
        let resource = Resource::builder_empty().with_service_name(service).build();
        let roots = Sampler::TraceIdRatioBased(ratio);

        let metrics = SdkMeterProvider::builder()
            .with_resource(resource.clone())
            .with_periodic_exporter(metric_exporter)
            .build();
        let providers = Self {
            traces: SdkTracerProvider::builder()
                .with_resource(resource.clone())
                .with_sampler(Sampler::ParentBased(Box::new(roots)))
                .with_batch_exporter(trace_exporter)
                .build(),
            logs: SdkLoggerProvider::builder()
                .with_resource(resource)
                .with_batch_exporter(log_exporter)
                .build(),
            meters: Meters::new(metrics.clone()),
            responses: ResponseMetrics::new(metrics.meter("kelson-telemetry")),
            closing: AtomicBool::new(false),
            result: OnceLock::new(),
        };

        // SDK builders can return a provider even if its worker failed to
        // start. Flush empty queues before publishing any instrumentation.
        let ready = providers
            .traces
            .force_flush()
            .and_then(|()| providers.logs.force_flush())
            .and_then(|()| metrics.force_flush());
        if let Err(source) = ready {
            let _ = providers.shutdown();

            return Err(otlp_setup("batch worker", source));
        }

        Ok(providers)
    }

    pub fn traces(self: &Arc<Self>) -> impl Layer<Registry> + use<> {
        // Both filters read the shared closing flag. Holding the providers
        // here also keeps meters alive after the last handle is dropped.
        let providers = Arc::clone(self);

        OpenTelemetryLayer::new(self.traces.tracer("kelson-telemetry")).with_filter(
            dynamic_filter_fn(move |metadata, _| {
                metadata.is_span()
                    && !providers.closing.load(Ordering::Acquire)
                    && exportable(metadata)
            }),
        )
    }

    pub fn logs(self: &Arc<Self>) -> impl Layer<Registry> + use<> {
        let providers = Arc::clone(self);

        OpenTelemetryTracingBridge::new(&self.logs).with_filter(dynamic_filter_fn(
            move |metadata, _| {
                metadata.is_event()
                    && !providers.closing.load(Ordering::Acquire)
                    && exportable(metadata)
            },
        ))
    }

    // Returns whether the event feeds a counter, even if the level filter rejects it.
    pub fn counts(&self, metadata: &Metadata<'_>) -> bool {
        ResponseMetrics::matches(metadata) && !self.closing.load(Ordering::Acquire)
    }

    pub fn record(&self, event: &Event<'_>) {
        let metadata = event.metadata();
        if self.counts(metadata) && exportable(metadata) {
            self.responses.record(event);
        }
    }

    pub fn meter(&self, name: &'static str) -> Option<Meter> {
        if self.closing.load(Ordering::Acquire) {
            return None;
        }

        Some(self.meters.current()?.meter(name))
    }

    pub fn install_global(&self) {
        if !self.closing.load(Ordering::Acquire) {
            global::install(self.traces.clone(), self.meters.clone());
        }
    }

    pub fn shutdown(&self) -> Result<(), Error> {
        let result = self.result.get_or_init(|| {
            self.closing.store(true, Ordering::Release);

            stop_workers(&self.traces, &self.logs, &self.meters)
        });

        result.map_err(|failure| match failure {
            ShutdownFailure::Provider(signal) => Error::OtlpShutdown { signal },
            ShutdownFailure::Timeout => Error::OtlpTimeout,
        })
    }
}
