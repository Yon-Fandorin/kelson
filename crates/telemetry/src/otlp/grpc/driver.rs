//! Runs the gRPC connections and export timers on a dedicated Tokio runtime.

use std::{error, future::Future, io, mem, sync::Arc, time::Duration};

use hyper_util::client::legacy::connect::HttpConnector;
use opentelemetry::Context;
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls_platform_verifier::Verifier;
use tokio::{
    runtime::{Builder, Runtime},
    time::{self, Instant, Timeout},
};
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};

use crate::otlp::timeout::EXPORT_TIMEOUT;

// How long a waiting request may hear nothing before the client pings.
const PING_AFTER: Duration = Duration::from_secs(1);

// How long a ping may go unanswered before the client drops the connection.
const PING_TIMEOUT: Duration = Duration::from_secs(1);

// The runtime that the three exporters connect on.
#[derive(Debug)]
pub struct Driver(Option<Runtime>);

impl Driver {
    pub fn start() -> io::Result<Self> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("kelson-otlp-grpc")
            // Everything on these threads is the transport's own work. Keep the scope that
            // stops it from being exported for as long as each thread lives.
            .on_thread_start(|| mem::forget(Context::enter_telemetry_suppressed_scope()))
            .enable_io()
            .enable_time()
            .build()?;

        Ok(Self(Some(runtime)))
    }

    // Returns a channel that connects on first use and is driven by this runtime.
    pub fn connect(&self, endpoint: &str) -> Result<Channel, Box<dyn error::Error + Send + Sync>> {
        let _context = self.0.as_ref().map(Runtime::enter);
        let mut channel = Endpoint::from_shared(endpoint.to_owned())?
            .timeout(EXPORT_TIMEOUT)
            // Tonic's request timeout does not cover connecting.
            .connect_timeout(EXPORT_TIMEOUT)
            // The connection outlives its requests, so one that a network dropped silently
            // would keep taking them. A failed ping closes it and the next request reconnects.
            .http2_keep_alive_interval(PING_AFTER)
            .keep_alive_timeout(PING_TIMEOUT);
        if endpoint.starts_with("https://") {
            // Verify as the HTTP client does: with the platform's verifier, and with the
            // crypto provider that the application installed, if it did.
            let provider = CryptoProvider::get_default()
                .cloned()
                .unwrap_or_else(|| Arc::new(aws_lc_rs::default_provider()));
            let verifier = Arc::new(Verifier::new(provider)?);
            channel = channel.tls_config_with_verifier(ClientTlsConfig::new(), verifier)?;
        }

        // `connect_lazy` limits only the TCP connection. With a connector passed in, the
        // limit covers the TLS handshake too.
        let mut connector = HttpConnector::new();
        connector.enforce_http(false);
        connector.set_nodelay(true);

        Ok(channel.connect_with_connector_lazy(connector))
    }

    // Create the timer on this runtime, then let the SDK worker poll the export.
    pub fn timeout_at<F: Future>(&self, deadline: Instant, export: F) -> Timeout<F> {
        let _context = self.0.as_ref().map(Runtime::enter);

        time::timeout_at(deadline, export)
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        // A plain drop blocks, which panics if the last exporter is dropped in async code.
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}
