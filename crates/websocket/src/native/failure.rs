//! Removes the request, response and unsent data from transport errors.

use std::sync::Arc;

use tokio_tungstenite::tungstenite::{
    Error,
    error::{CapacityError, UrlError},
    http::uri,
};

use super::refusal::refusal;
use crate::WebSocketError;

pub fn sanitize(error: Error) -> WebSocketError {
    match error {
        Error::ConnectionClosed | Error::AlreadyClosed => WebSocketError::Closed,
        Error::Io(error) => WebSocketError::Io(Arc::new(error)),
        Error::Capacity(CapacityError::MessageTooLong { .. }) => WebSocketError::MessageTooLarge,
        Error::Protocol(error) => WebSocketError::Protocol(error),
        Error::WriteBufferFull(_) => WebSocketError::WriteBufferFull,
        Error::Utf8(_) => WebSocketError::InvalidUtf8,
        Error::Url(UrlError::TlsFeatureNotEnabled) => WebSocketError::TlsNotConfigured,
        Error::Url(_) => WebSocketError::InvalidUrl,
        Error::HttpFormat(error) if error.is::<uri::InvalidUri>() => WebSocketError::InvalidUrl,
        Error::Http(response) => refusal(&response),
        Error::Capacity(CapacityError::TooManyHeaders)
        | Error::HttpFormat(_)
        | Error::AttackAttempt
        | Error::Tls(_) => WebSocketError::Handshake,
    }
}

#[cfg(test)]
mod tests;
