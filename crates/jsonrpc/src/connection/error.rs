#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use std::sync::Arc;
use std::{borrow::Cow, error::Error as _, fmt, time::Duration};

use kelson_error::{Args, Code, CodeInfo, CodedError, Kind, register_error};
use thiserror::Error;

#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use crate::FrameError;
#[cfg(feature = "websocket")]
use crate::websocket::WebSocketError;
use crate::{CodecError, RemoteError};

/// Failure to establish or use a JSON-RPC connection.
///
/// [`CodedError::kind`] returns:
///
/// - [`Kind::Unavailable`] for a connection that was lost or could not be made, including a
///   WebSocket peer that stayed silent for the whole limit of
///   `websocket::Connector::keep_alive_timeout`, and for a WebSocket upgrade that a server put off
///   with 429 or 503.
/// - [`Kind::ResourceExhausted`] for [`Self::Busy`].
/// - The local kind of [`RemoteError`] for [`Self::Remote`]. To act on the peer's own kind, call
///   [`RemoteError::peer_kind`].
/// - [`Kind::Internal`] for everything else, such as a wrong setting, a broken protocol or a
///   mistake in the calling code.
///
/// A TLS failure while `websocket::connect` sets up a `wss://` connection is `Internal`, because
/// the next attempt is likely to fail the same way. Examples are an untrusted certificate or one
/// for another name, an answer that is not TLS, a server that wants a client certificate and an
/// operating system without CA certificates. A connection that closes or fails during the handshake
/// is `Unavailable`, also when a server without TLS closes it without an answer. A TLS error on a
/// connection that was already set up is `Unavailable` too. A TLS 1.3 server's refusal of your
/// client certificate is also `Unavailable` if you encrypted the stream yourself and upgraded it
/// with `websocket::Connector::connect_stream`.
///
/// `Unavailable` advises a retry, but the peer may already have run a request
/// that was sent before the connection was lost. Check that before you repeat a
/// call with side effects.
///
/// `Debug` writes the message, followed by the message of each cause. If you
/// supply the transport, keep secrets out of its error messages.
#[derive(Clone, Error)]
#[non_exhaustive]
pub enum ConnectionError {
    /// The peer replied with an error. A failed resume or unsubscribe closes the
    /// connection. Other peer failures leave it usable.
    #[error("{0}")]
    Remote(#[from] RemoteError),
    /// The outbound message failed validation before I/O.
    #[error(transparent)]
    Invalid(#[from] CodecError),
    /// The command piped the child's stderr and the pipe has not been taken, so
    /// nothing was sent. Take it with
    /// [`Connection::take_stderr`](crate::Connection::take_stderr) and read it. This
    /// error does not close the connection. If the connection has already
    /// failed, operations report why after you take the pipe.
    #[error("child stderr is piped but not taken: call take_stderr() and read it")]
    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    StderrNotTaken,
    /// The peer closed the connection or the local side stopped it.
    /// For an attached child, `Connection::wait_child` returns its exit status
    /// without consuming the connection. [`Connection::shutdown`](crate::Connection::shutdown)
    /// finishes cleanup and returns the same status.
    #[error("JSON-RPC connection closed")]
    Closed,
    /// As many calls as
    /// [`ConnectionBuilder::max_concurrent_requests`](crate::ConnectionBuilder::max_concurrent_requests)
    /// allows are waiting for a reply, so the request was not sent.
    #[error("JSON-RPC connection busy")]
    Busy,
    /// [`Connection::initialize`](crate::Connection::initialize) or
    /// [`Connection::resume`](crate::Connection::resume) was called on a connection that
    /// had already negotiated. Nothing was sent.
    #[error("kelson extensions already negotiated")]
    AlreadyNegotiated,
    /// A subscription is already active or being set up on this connection,
    /// which holds one at a time. Nothing was sent.
    #[error("kelson subscription already active")]
    AlreadySubscribed,
    /// A [call stream](crate::Connection::call_stream) is already open on this
    /// connection. A peer without kelson extensions does not say which call a
    /// message belongs to, so the connection holds one stream at a time. Nothing
    /// was sent.
    #[error("JSON-RPC call stream already open")]
    AlreadyStreaming,
    /// [`CallStream::reply`](crate::CallStream::reply) was called before
    /// [`recv`](crate::CallStream::recv) or [`try_recv`](crate::CallStream::try_recv)
    /// reached the end of the stream.
    #[error("JSON-RPC call stream not read to its end")]
    StreamNotEnded,
    /// A notification or a subscription event found no room, or the peer left
    /// too many refusals unread, so the connection has ended. In a browser, this
    /// also ends a connection whose messages arrive faster than its driver takes
    /// them. Reconnect before resuming. For NDJSON,
    /// `ConnectionBuilder::wait_when_full` lets the reader wait for room.
    #[error("JSON-RPC receiver fell behind")]
    Overflow,
    /// A notification or a progress item for a
    /// [`Connection::call_stream`](crate::Connection::call_stream) found no room, so that
    /// call failed. The connection stays open. [`CallStream`](crate::CallStream)
    /// describes where the messages that follow go. For NDJSON,
    /// `ConnectionBuilder::wait_when_full` lets the reader wait for room.
    #[error("JSON-RPC call stream fell behind")]
    StreamOverflow,
    /// The operation requires kelson extensions, a dedicated subscription method
    /// or a different transport. `Connection::close_with` requires a WebSocket.
    /// A missing kelson support indicator in the parameters or peer response
    /// also causes [`Connection::initialize`](crate::Connection::initialize) and
    /// [`Connection::resume`](crate::Connection::resume) to return this error.
    #[error("operation requires kelson extensions, a subscription method or a WebSocket")]
    Unsupported,
    /// A result did not match the type that a call asked for, or an extension message or a
    /// local subscription argument was invalid.
    #[error("invalid message content")]
    Protocol,
    /// The peer sent a message or WebSocket frame over the limit of this connection, which has
    /// ended. An outgoing message over the limit is [`Self::Invalid`].
    #[error("received JSON-RPC message exceeds the configured size limit")]
    MessageTooLarge,
    /// The NDJSON connection failed. A browser build does not have this variant, so code for both
    /// targets asks [`Self::is_transient`] or [`CodedError::kind`] instead.
    #[cfg(all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    #[error("NDJSON connection failed")]
    Frame(#[source] Arc<FrameError>),
    /// The peer sent text that could not be decoded as JSON-RPC.
    #[cfg(feature = "websocket")]
    #[error("invalid JSON-RPC WebSocket message")]
    Decode(#[source] CodecError),
    /// Opening or using a WebSocket failed. See [`Self::upgrade_status`] for refusals.
    #[cfg(feature = "websocket")]
    #[error("WebSocket connection failed")]
    WebSocket(#[source] WebSocketError),
}

impl ConnectionError {
    /// Returns whether a new connection may succeed where this one failed,
    /// without a change to your code or settings.
    ///
    /// Only a failure of the connection itself is transient:
    ///
    /// - The connection closed, its I/O failed or it was cut off, or it stayed silent for the whole
    ///   keep-alive limit. [`Self::Closed`] does not say who closed the connection, so this
    ///   includes a [`Connection`](crate::Connection) that you dropped or shut down.
    /// - The DNS lookup or the TCP connection failed.
    /// - In a browser, a connection did not open, whatever the cause.
    /// - A server refused the WebSocket upgrade with 408, 425, 429 or a status from 500 to 599.
    /// - The connection ended with [`Self::Overflow`].
    ///
    /// Everything else is not. A new connection would meet the same wrong setting, TLS failure,
    /// broken protocol, message over the limit or mistake in the calling code. A call that failed
    /// while the connection stayed open, such as [`Self::Busy`] or [`Self::StreamOverflow`],
    /// needs no new connection. [`Self::Remote`] is never transient, since the peer did answer.
    /// To decide whether to try that request again, ask [`Kind::client_retry`] with
    /// [`CodedError::kind`], which reads an overloaded peer as unavailable.
    ///
    /// `true` means that connecting again is worth a try. It does not make a call safe to send
    /// again, since the peer may already have run it. Some failures that are likely to repeat look
    /// like a lost connection, so they are transient too: a refusal of your client certificate on
    /// a stream that you encrypted yourself, a server without TLS that closes a `wss://` handshake
    /// without an answer, and a server that closes an upgraded WebSocket to turn you away.
    /// Before reconnecting, check
    /// [`Disconnect::peer_close_code`](crate::Disconnect::peer_close_code) for a code such as 1008
    /// (policy violation).
    ///
    /// The answer can differ from [`CodedError::kind`], which says what a service that fails
    /// with this error reports to its own caller. A refusal with 502, for example, is
    /// [`Kind::Internal`] and transient, and so is [`Self::Overflow`].
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Closed | Self::Overflow => true,
            #[cfg(all(
                feature = "io",
                not(all(target_arch = "wasm32", target_os = "unknown"))
            ))]
            Self::Frame(error) => matches!(**error, FrameError::Io(_) | FrameError::Truncated),
            #[cfg(feature = "websocket")]
            Self::WebSocket(error) => error.is_transient(),
            #[cfg(feature = "websocket")]
            Self::Decode(_) => false,
            #[cfg(all(
                feature = "ipc",
                not(all(target_arch = "wasm32", target_os = "unknown"))
            ))]
            Self::StderrNotTaken => false,
            Self::Remote(_)
            | Self::Invalid(_)
            | Self::Busy
            | Self::AlreadyNegotiated
            | Self::AlreadySubscribed
            | Self::AlreadyStreaming
            | Self::StreamNotEnded
            | Self::StreamOverflow
            | Self::Unsupported
            | Self::Protocol
            | Self::MessageTooLarge => false,
        }
    }
}

#[cfg(feature = "websocket")]
impl ConnectionError {
    /// Returns the HTTP status with which a server refused a WebSocket
    /// upgrade, such as 401 or 503, and `None` for every other error. The
    /// status is known only from an HTTP/1.1 response that the client could
    /// read, so an HTTP/1.0 refusal or one with too large a head gives `None`.
    ///
    /// A 429 or 503 refusal has [`Kind::Unavailable`], and
    /// [`CodedError::retry_after`] returns the delay of its `Retry-After`
    /// header when that is given in seconds. The server chooses the value, so
    /// set your own maximum before you wait.
    ///
    /// [`CodedError::status`] is a different value: the status with which a
    /// local service reports this error.
    #[must_use]
    pub fn upgrade_status(&self) -> Option<u16> {
        let Self::WebSocket(error) = self else {
            return None;
        };

        error.upgrade_status()
    }
}

#[cfg(feature = "websocket")]
impl From<WebSocketError> for ConnectionError {
    fn from(error: WebSocketError) -> Self {
        match error {
            WebSocketError::Closed => Self::Closed,
            WebSocketError::Overflow => Self::Overflow,
            WebSocketError::MessageTooLarge => Self::MessageTooLarge,
            WebSocketError::SendTooLarge => Self::Invalid(CodecError::TooLarge),
            error => Self::WebSocket(error),
        }
    }
}

// `Debug` output of a transport source can contain arbitrary handshake headers and response
// bodies, so only the message of each cause is written.
impl fmt::Debug for ConnectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)?;

        let mut cause = match self {
            // The message of `Remote` is already that of the peer error.
            Self::Remote(remote) => remote.source(),
            _ => self.source(),
        };

        while let Some(error) = cause {
            write!(f, ": {error}")?;
            cause = error.source();
        }

        Ok(())
    }
}

#[register_error]
impl CodedError for ConnectionError {
    fn code(&self) -> Code<'static> {
        self.kind().default_code()
    }

    fn kind(&self) -> Kind {
        match self {
            Self::Remote(remote) => remote.kind(),
            Self::Closed => Kind::Unavailable,
            Self::Busy => Kind::ResourceExhausted,
            #[cfg(all(
                feature = "io",
                not(all(target_arch = "wasm32", target_os = "unknown"))
            ))]
            Self::Frame(error) if matches!(**error, FrameError::Io(_) | FrameError::Truncated) => {
                Kind::Unavailable
            },
            #[cfg(feature = "websocket")]
            Self::WebSocket(error) => match error.upgrade_status() {
                Some(429 | 503) => Kind::Unavailable,
                None if error.is_transient() => Kind::Unavailable,
                _ => Kind::Internal,
            },
            _ => Kind::Internal,
        }
    }

    fn args(&self) -> Args {
        Args::new()
    }

    fn public_message(&self) -> Option<Cow<'_, str>> {
        None
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Remote(remote) => remote.retry_after(),
            #[cfg(feature = "websocket")]
            Self::WebSocket(error) => error.retry_after(),
            _ => None,
        }
    }

    fn codes() -> &'static [CodeInfo] {
        // All local codes are already listed by kelson-error.
        &[]
    }
}
