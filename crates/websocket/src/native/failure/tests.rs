use std::{error::Error as _, io};

use tokio_tungstenite::tungstenite::{
    Error, Message,
    error::{CapacityError, UrlError},
};

use super::sanitize;
use crate::WebSocketError;

#[test]
fn transport_errors_drop_sensitive_payloads_and_keep_io_causes() {
    for error in [
        Error::WriteBufferFull(Box::new(Message::text("private login"))),
        Error::Url(UrlError::UnableToConnect("ws://private".into())),
        Error::Utf8("private text".into()),
    ] {
        let reduced = sanitize(error);
        assert!(!format!("{reduced} {reduced:?}").contains("private"));
        assert!(reduced.source().is_none());
        assert!(!reduced.is_transient());
    }

    let io = sanitize(Error::Io(io::Error::other("broken stream")));
    assert_eq!(io.source().unwrap().to_string(), "broken stream");
    assert!(!io.to_string().contains("broken stream"));
    assert!(matches!(
        sanitize(Error::Capacity(CapacityError::TooManyHeaders)),
        WebSocketError::Handshake
    ));
}

#[test]
fn closed_connections_are_distinct_from_failed_handshakes() {
    for error in [Error::ConnectionClosed, Error::AlreadyClosed] {
        let case = format!("{error:?}");
        assert!(matches!(sanitize(error), WebSocketError::Closed), "{case}");
    }

    assert!(matches!(
        sanitize(Error::AttackAttempt),
        WebSocketError::Handshake
    ));
}
