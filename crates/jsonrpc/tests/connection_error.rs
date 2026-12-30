//! The kind of each `ConnectionError`, whether it is transient, and its `Debug` output.

#![cfg(any(feature = "io", feature = "websocket"))]

#[cfg(feature = "websocket")]
use std::time::Duration;
use std::{io, sync::Arc};

#[cfg(feature = "io")]
use kelson_jsonrpc::FrameError;
#[cfg(feature = "websocket")]
use kelson_jsonrpc::websocket::WebSocketError;
#[cfg(feature = "websocket")]
use kelson_jsonrpc::websocket::tungstenite::error::ProtocolError;
use kelson_jsonrpc::{
    CodecError, ConnectionError, JsonRpcError, RemoteError,
    error::{CodedError, Kind},
};

#[test]
fn each_error_has_its_documented_kind() {
    #[cfg(feature = "io")]
    let frame = |error| ConnectionError::Frame(Arc::new(error));
    #[cfg(feature = "io")]
    let broken_pipe = io::Error::from(io::ErrorKind::BrokenPipe);
    let remote = |kind: Kind| {
        ConnectionError::from(RemoteError::external(JsonRpcError {
            code: i64::from(kind.grpc_code()),
            message: "private".into(),
            data: None,
        }))
    };

    for (error, kind) in [
        (ConnectionError::Closed, Kind::Unavailable),
        #[cfg(feature = "io")]
        (frame(FrameError::Io(broken_pipe)), Kind::Unavailable),
        #[cfg(feature = "io")]
        (frame(FrameError::Truncated), Kind::Unavailable),
        #[cfg(feature = "io")]
        (frame(CodecError::InvalidJson.into()), Kind::Internal),
        #[cfg(feature = "io")]
        (frame(FrameError::BareCarriageReturn), Kind::Internal),
        (ConnectionError::Busy, Kind::ResourceExhausted),
        (ConnectionError::AlreadyNegotiated, Kind::Internal),
        (ConnectionError::AlreadySubscribed, Kind::Internal),
        (ConnectionError::AlreadyStreaming, Kind::Internal),
        (ConnectionError::StreamNotEnded, Kind::Internal),
        (
            ConnectionError::Invalid(CodecError::TooLarge),
            Kind::Internal,
        ),
        #[cfg(feature = "ipc")]
        (ConnectionError::StderrNotTaken, Kind::Internal),
        (ConnectionError::Overflow, Kind::Internal),
        (ConnectionError::StreamOverflow, Kind::Internal),
        (ConnectionError::Unsupported, Kind::Internal),
        (ConnectionError::Protocol, Kind::Internal),
        (ConnectionError::MessageTooLarge, Kind::Internal),
        // The caller of this service did not cause the failure of an upstream call.
        (remote(Kind::Unavailable), Kind::Unavailable),
        (remote(Kind::ResourceExhausted), Kind::Unavailable),
        (remote(Kind::DeadlineExceeded), Kind::DeadlineExceeded),
        (remote(Kind::NotFound), Kind::Internal),
    ] {
        assert_eq!(error.kind(), kind, "{error:?}");
    }
}

#[cfg(feature = "websocket")]
#[test]
fn a_websocket_error_is_unavailable_only_for_a_lost_connection() {
    let connect = |kind: io::ErrorKind| WebSocketError::Connect(Arc::new(kind.into()));
    let lost = |kind: io::ErrorKind| WebSocketError::Io(Arc::new(kind.into()));
    for (cause, kind) in [
        (WebSocketError::Closed, Kind::Unavailable),
        (WebSocketError::TimedOut, Kind::Unavailable),
        (lost(io::ErrorKind::ConnectionReset), Kind::Unavailable),
        (lost(io::ErrorKind::InvalidData), Kind::Unavailable),
        (
            WebSocketError::Protocol(ProtocolError::HandshakeIncomplete),
            Kind::Unavailable,
        ),
        (
            WebSocketError::Protocol(ProtocolError::ResetWithoutClosingHandshake),
            Kind::Unavailable,
        ),
        (
            WebSocketError::Protocol(ProtocolError::MaskedFrameFromServer),
            Kind::Internal,
        ),
        (
            WebSocketError::Protocol(ProtocolError::WrongHttpVersion),
            Kind::Internal,
        ),
        (WebSocketError::InvalidUrl, Kind::Internal),
        (WebSocketError::Handshake, Kind::Internal),
        (WebSocketError::InvalidUtf8, Kind::Internal),
        (WebSocketError::Binary, Kind::Internal),
        (WebSocketError::PlaintextNotAllowed, Kind::Internal),
        (WebSocketError::TlsNotConfigured, Kind::Internal),
        (connect(io::ErrorKind::ConnectionRefused), Kind::Unavailable),
        (connect(io::ErrorKind::TimedOut), Kind::Unavailable),
        (connect(io::ErrorKind::Other), Kind::Unavailable),
        (connect(io::ErrorKind::InvalidInput), Kind::Internal),
        (connect(io::ErrorKind::InvalidData), Kind::Internal),
    ] {
        let error = ConnectionError::from(cause);
        assert_eq!(error.kind(), kind, "{error:?}");
        assert_eq!(error.is_transient(), kind == Kind::Unavailable, "{error:?}");
        assert_eq!(error.upgrade_status(), None, "{error:?}");
    }

    let error = ConnectionError::Decode(CodecError::InvalidJson);
    assert_eq!(error.kind(), Kind::Internal);
    assert!(!error.is_transient());
}

#[test]
fn only_a_failure_of_the_connection_is_transient() {
    #[cfg(feature = "io")]
    let frame = |error| ConnectionError::Frame(Arc::new(error));
    #[cfg(feature = "io")]
    let broken_pipe = io::Error::from(io::ErrorKind::BrokenPipe);
    let remote = |kind: Kind| {
        ConnectionError::from(RemoteError::external(JsonRpcError {
            code: i64::from(kind.grpc_code()),
            message: "private".into(),
            data: None,
        }))
    };

    for (error, transient) in [
        (ConnectionError::Closed, true),
        (ConnectionError::Overflow, true),
        #[cfg(feature = "io")]
        (frame(FrameError::Io(broken_pipe)), true),
        #[cfg(feature = "io")]
        (frame(FrameError::Truncated), true),
        // A peer that breaks the protocol or the message limit does it again.
        (ConnectionError::MessageTooLarge, false),
        #[cfg(feature = "io")]
        (frame(CodecError::InvalidJson.into()), false),
        #[cfg(feature = "io")]
        (frame(FrameError::BareCarriageReturn), false),
        #[cfg(feature = "io")]
        (frame(FrameError::WriterClosed), false),
        // One call failed, and the connection is still open.
        (ConnectionError::StreamOverflow, false),
        (ConnectionError::Busy, false),
        // The calling code made a mistake, or the peer cannot do what it asks.
        (ConnectionError::Invalid(CodecError::TooLarge), false),
        #[cfg(feature = "ipc")]
        (ConnectionError::StderrNotTaken, false),
        (ConnectionError::AlreadyNegotiated, false),
        (ConnectionError::AlreadySubscribed, false),
        (ConnectionError::AlreadyStreaming, false),
        (ConnectionError::StreamNotEnded, false),
        (ConnectionError::Unsupported, false),
        (ConnectionError::Protocol, false),
        // The peer answered. `Kind::client_retry` judges that answer.
        (remote(Kind::Unavailable), false),
        (remote(Kind::ResourceExhausted), false),
        (remote(Kind::DeadlineExceeded), false),
        (remote(Kind::NotFound), false),
    ] {
        assert_eq!(error.is_transient(), transient, "{error:?}");
    }
}

#[cfg(feature = "websocket")]
#[test]
fn socket_failures_keep_the_direction_of_the_size_error() {
    assert!(matches!(
        ConnectionError::from(WebSocketError::SendTooLarge),
        ConnectionError::Invalid(CodecError::TooLarge)
    ));
    assert!(matches!(
        ConnectionError::from(WebSocketError::MessageTooLarge),
        ConnectionError::MessageTooLarge
    ));
    assert!(matches!(
        ConnectionError::from(WebSocketError::Overflow),
        ConnectionError::Overflow
    ));
    assert!(matches!(
        ConnectionError::from(WebSocketError::Closed),
        ConnectionError::Closed
    ));
    assert!(matches!(
        ConnectionError::from(WebSocketError::Handshake),
        ConnectionError::WebSocket(WebSocketError::Handshake)
    ));
}

#[cfg(feature = "websocket")]
#[test]
fn a_refused_upgrade_is_transient_if_the_server_may_accept_it_later() {
    for status in [
        200, 301, 302, 400, 401, 403, 404, 408, 409, 425, 426, 429, 451, 500, 501, 502, 503, 504,
        599,
    ] {
        let delay = Some(Duration::from_secs(7));
        let error = ConnectionError::from(WebSocketError::Refused {
            status,
            retry_after: delay,
        });
        assert_eq!(error.upgrade_status(), Some(status));
        let unavailable = matches!(status, 429 | 503);
        assert_eq!(
            error.kind(),
            if unavailable {
                Kind::Unavailable
            } else {
                Kind::Internal
            },
            "{status}"
        );
        assert_eq!(
            error.retry_after(),
            if unavailable { delay } else { None },
            "{status}"
        );
        assert_eq!(
            error.is_transient(),
            matches!(status, 408 | 425 | 429 | 500..=599),
            "{status}"
        );
    }
}

#[test]
fn debug_output_adds_the_message_of_each_cause() {
    #[cfg(feature = "io")]
    {
        let cause = FrameError::Codec(CodecError::InvalidJson);
        let error = ConnectionError::Frame(Arc::new(cause));
        assert_eq!(
            format!("{error:?}"),
            "NDJSON connection failed: invalid JSON"
        );
    }
    #[cfg(feature = "websocket")]
    {
        let message = "peer refused the connection";
        let cause = io::Error::other(message);
        let error = ConnectionError::from(WebSocketError::Connect(Arc::new(cause)));
        let debug = format!("{error:?}");
        assert_eq!(debug.matches(message).count(), 1, "{debug}");
    }

    // The message of a peer error is that of its cause, so it appears once.
    let remote = RemoteError::external(JsonRpcError {
        code: -32601,
        message: "private".into(),
        data: None,
    });
    let error = ConnectionError::from(remote);
    assert_eq!(format!("{error:?}"), "remote call failed (-32601)");
}
