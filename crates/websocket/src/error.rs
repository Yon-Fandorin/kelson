use std::{io, sync::Arc, time::Duration};

use thiserror::Error;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tokio_tungstenite::tungstenite::error::ProtocolError;

/// Failure to open, use or close a WebSocket.
///
/// Upgrade refusals retain only the status and a possible retry delay.
/// Use [`std::error::Error::source`] for the underlying connection, I/O or
/// protocol error. A stream's I/O error can contain application data.
#[derive(Clone, Debug, Error)]
#[non_exhaustive]
pub enum WebSocketError {
    /// The native client received an address that is malformed, has no host or uses an
    /// unsupported scheme. Browsers report a rejected URL as [`Self::Connect`].
    #[error("invalid WebSocket URL")]
    InvalidUrl,
    /// Opening a secure URL on Tokio requires the `tls` feature or the `rustls` feature
    /// with a configuration from `Connector::tls_config`.
    #[error(
        "to use a wss URL, enable the tls feature or enable the rustls feature and call tls_config()"
    )]
    TlsNotConfigured,
    /// A plaintext URL resolved to at least one non-loopback address.
    #[error("use wss or explicitly allow unencrypted connections with allow_plaintext()")]
    PlaintextNotAllowed,
    /// Address lookup, connection setup or TLS negotiation failed.
    #[error("could not connect")]
    Connect(#[source] Arc<io::Error>),
    /// The peer or `WebSocket::accept` refused the upgrade with an HTTP status.
    #[error("WebSocket upgrade refused with HTTP status {status}")]
    Refused {
        /// HTTP response status.
        status: u16,
        /// Delay requested in seconds with a 429 or 503 response.
        retry_after: Option<Duration>,
    },
    /// The HTTP handshake could not be constructed or read.
    #[error("WebSocket handshake failed")]
    Handshake,
    /// The underlying stream failed during the upgrade or message exchange.
    #[error("WebSocket I/O failed")]
    Io(#[source] Arc<io::Error>),
    /// The handshake or a frame violated a WebSocket rule.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    #[error("WebSocket protocol error")]
    Protocol(#[source] ProtocolError),
    /// The peer sent invalid UTF-8.
    #[error("invalid WebSocket UTF-8")]
    InvalidUtf8,
    /// A frame did not fit the write buffer. This error ends the connection.
    #[error("WebSocket write buffer full")]
    WriteBufferFull,
    /// The local endpoint cannot send this close code.
    #[error("invalid WebSocket close code {0}")]
    InvalidCloseCode(u16),
    /// The next message was binary. The receiver can read the following message.
    #[error("expected a WebSocket text message")]
    Binary,
    /// An incoming message or frame exceeded the limit and ended the connection.
    #[error("incoming WebSocket message too large")]
    MessageTooLarge,
    /// The outgoing message exceeded the limit before any I/O.
    #[error("outgoing WebSocket message too large")]
    SendTooLarge,
    /// The browser receive queue filled up.
    #[error("WebSocket receive queue full")]
    Overflow,
    /// The connection ended or a native send was interrupted during I/O.
    #[error("WebSocket closed")]
    Closed,
    /// The native keep-alive timer expired.
    #[error("WebSocket keep-alive timed out")]
    TimedOut,
    /// Serialization failed before the message was sent.
    #[cfg(feature = "json")]
    #[error("cannot encode WebSocket message as JSON")]
    Encode,
    /// The incoming text could not be read as the requested type.
    #[cfg(feature = "json")]
    #[error("cannot decode WebSocket JSON at line {line} column {column}")]
    Decode {
        /// Line reported by the JSON parser.
        line: usize,
        /// Column reported by the JSON parser.
        column: usize,
    },
}

impl WebSocketError {
    /// Returns the HTTP status of a refused upgrade, unavailable in browsers.
    #[must_use]
    pub fn upgrade_status(&self) -> Option<u16> {
        match self {
            Self::Refused { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Returns a delay in seconds from a 429 or 503 response. Set an application maximum.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Refused {
                status: 429 | 503,
                retry_after,
            } => *retry_after,
            _ => None,
        }
    }

    /// Returns whether a new connection might succeed without a configuration change.
    /// The peer may already have processed an interrupted send.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Connect(error) => !matches!(
                error.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData
            ),
            Self::Refused { status, .. } => matches!(status, 408 | 425 | 429 | 500..=599),
            Self::Io(_) | Self::Overflow | Self::Closed | Self::TimedOut => true,
            #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
            Self::Protocol(error) => matches!(
                error,
                ProtocolError::HandshakeIncomplete | ProtocolError::ResetWithoutClosingHandshake
            ),
            _ => false,
        }
    }
}
