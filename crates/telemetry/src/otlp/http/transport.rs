//! Sends OTLP requests over HTTP and reports failures and recovery.

use std::io::Read;

use async_trait::async_trait;
use opentelemetry_http::{Bytes, HttpClient, HttpError, Request, Response};
use reqwest::{
    blocking::{Client, Request as HttpRequest},
    header::HeaderMap,
};

use crate::{
    otlp::{outage::Outage, timeout::EXPORT_TIMEOUT},
    subscriber::DIAGNOSTICS,
};

const MAX_RESPONSE_MIB: u64 = 4;

const MAX_RESPONSE_BYTES: u64 = MAX_RESPONSE_MIB * 1024 * 1024;

#[derive(Debug)]
pub struct Transport {
    client: Client,
    headers: HeaderMap,
    signal: &'static str,
    outage: Outage,
}

impl Transport {
    pub fn new(client: Client, headers: HeaderMap, signal: &'static str) -> Self {
        Self {
            client,
            headers,
            signal,
            outage: Outage::default(),
        }
    }

    fn send(&self, request: Request<Bytes>) -> Result<Response<Bytes>, HttpError> {
        // The blocking client's timeout alone restarts on every read. Set
        // the underlying request deadline too, including the response body.
        let mut request = HttpRequest::try_from(request)?;
        *request.timeout_mut() = Some(EXPORT_TIMEOUT);
        // Add the configured headers here. The SDK's header option percent-decodes values.
        request.headers_mut().extend(self.headers.clone());
        let response = self.client.execute(request)?;
        let status = response.status();
        let response_headers = response.headers().clone();

        let mut bytes = Vec::new();
        // The SDK needs the status and headers to decide whether to retry a failed request.
        // Reading a truncated error body would turn a refusal into a transport error.
        if status.is_success() {
            response
                .take(MAX_RESPONSE_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_RESPONSE_BYTES {
                return Err(format!("OTLP response exceeded {MAX_RESPONSE_MIB} MiB").into());
            }
        }

        let mut response = Response::builder()
            .status(status)
            .body(Bytes::from(bytes))?;
        *response.headers_mut() = response_headers;

        Ok(response)
    }
}

#[async_trait]
impl HttpClient for Transport {
    async fn send_bytes(&self, request: Request<Bytes>) -> Result<Response<Bytes>, HttpError> {
        let response = self.send(request);
        let failed = !response.as_ref().is_ok_and(|r| r.status().is_success());
        if !self.outage.changes(failed) {
            return response;
        }

        if failed {
            // The status alone, because a response body can repeat request data.
            let status = response.as_ref().ok().map(|r| r.status().as_u16());
            tracing::warn!(
                target: DIAGNOSTICS,
                signal = self.signal,
                status,
                "OTLP HTTP export failed"
            );
        } else {
            tracing::info!(target: DIAGNOSTICS, signal = self.signal, "OTLP HTTP export recovered");
        }

        response
    }
}
