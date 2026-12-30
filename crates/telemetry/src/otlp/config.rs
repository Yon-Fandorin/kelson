//! OTLP settings and their validated form for the exporters.

use std::fmt;

use reqwest::header::HeaderMap;

use super::{
    endpoint::{is_local, parse_endpoint},
    headers::{check_grpc_headers, header_map},
};
use crate::Error;

/// Transport of OTLP export requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OtlpProtocol {
    /// Binary protobuf over HTTP, usually on port 4318.
    #[default]
    HttpProtobuf,

    /// gRPC, usually on port 4317. It requires the `otlp-grpc` feature.
    Grpc,
}

/// Settings for exporting spans, metrics and logs to one OTLP collector.
#[derive(Clone)]
#[must_use]
pub struct OtlpConfig {
    service: String,
    endpoint: String,
    protocol: OtlpProtocol,
    headers: Vec<(String, String)>,
    ratio: f64,
}

impl OtlpConfig {
    /// Sets a nonblank service name and the HTTP or HTTPS address of the collector,
    /// such as `http://localhost:4318`. Over HTTP the exporter appends `/v1/traces`,
    /// `/v1/logs` and `/v1/metrics` to the address, after its path if it has one, as
    /// in `https://collector.example/otlp`. [`init`](crate::init) rejects an address
    /// with credentials, a query or a fragment. Plain HTTP sends telemetry
    /// unencrypted, so use it only on a network you trust.
    pub fn new(service: impl Into<String>, endpoint: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            endpoint: endpoint.into(),
            protocol: OtlpProtocol::default(),
            headers: Vec::new(),
            ratio: 1.0,
        }
    }

    /// Selects the transport. The default is [`OtlpProtocol::HttpProtobuf`].
    ///
    /// For [`OtlpProtocol::Grpc`], give the collector address without a path, such as
    /// `http://localhost:4317`. [`init`](crate::init) rejects a path, and rejects gRPC
    /// in a build without the `otlp-grpc` feature.
    pub fn protocol(mut self, protocol: OtlpProtocol) -> Self {
        self.protocol = protocol;

        self
    }

    /// Sends a header with every export request, such as `authorization` for a
    /// collector that requires it. Names ignore case, and a later value replaces an
    /// earlier one. [`init`](crate::init) rejects a malformed name or value and a header
    /// that frames the request, such as `content-type` or `host`. Over gRPC it also
    /// rejects a name that starts with `grpc-` or ends with `-bin`. The configuration's
    /// `Debug` output and setup errors omit the value. A collector can echo it in
    /// transport diagnostics or SDK logs.
    ///
    /// Plain HTTP sends the value unencrypted, so use HTTPS unless you trust the network.
    /// When headers go over plain HTTP to another host, [`init`](crate::init) warns on
    /// `kelson::telemetry::export`. Standard error shows the warning only if the filter
    /// enables WARN for that target.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));

        self
    }

    /// Samples this fraction of root traces (0 through 1, default 1).
    /// Children follow their parent. Logs and metrics are independent.
    pub fn trace_sample_ratio(mut self, ratio: f64) -> Self {
        self.ratio = ratio;

        self
    }
}

pub struct ValidatedOtlp {
    pub service: String,
    // The exporter requires an ASCII address without a trailing slash.
    pub endpoint: String,
    pub protocol: OtlpProtocol,
    pub headers: HeaderMap,
    pub ratio: f64,
    // Whether header values reach another host without encryption.
    pub exposes_headers: bool,
}

impl TryFrom<OtlpConfig> for ValidatedOtlp {
    type Error = Error;

    fn try_from(config: OtlpConfig) -> Result<Self, Error> {
        if config.service.trim().is_empty() {
            return Err(Error::InvalidServiceName);
        }

        if !(0.0..=1.0).contains(&config.ratio) {
            return Err(Error::InvalidSampleRatio);
        }

        let url = parse_endpoint(&config.endpoint)?;
        let host = url.host_str().ok_or(Error::InvalidOtlpEndpoint)?;
        let path = url.path().trim_end_matches('/');
        let headers = header_map(&config.headers)?;
        if config.protocol == OtlpProtocol::Grpc {
            if !path.is_empty() {
                return Err(Error::OtlpGrpcPath);
            }

            check_grpc_headers(&config.headers)?;
        }

        let origin = url.origin().ascii_serialization();
        let exposes_headers = !headers.is_empty() && url.scheme() == "http" && !is_local(host);

        Ok(Self {
            service: config.service,
            endpoint: format!("{origin}{path}"),
            protocol: config.protocol,
            headers,
            ratio: config.ratio,
            exposes_headers,
        })
    }
}

impl fmt::Debug for OtlpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtlpConfig").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
