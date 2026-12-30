//! Exports traces, logs and metrics to an OTLP collector.

mod config;
mod endpoint;
mod environment;
mod export_filter;
mod global;
#[cfg(feature = "otlp-grpc")]
mod grpc;
mod headers;
mod http;
mod meters;
mod outage;
mod providers;
mod response_metrics;
mod shutdown;
mod timeout;

pub use self::{
    config::{OtlpConfig, OtlpProtocol, ValidatedOtlp},
    providers::Providers,
    shutdown::SHUTDOWN_TIMEOUT_TEXT,
};
