use std::error::Error as _;

use kelson_websocket::WebSocketError;
use tokio_tungstenite::tungstenite::error::ProtocolError;

#[test]
fn only_interrupted_protocol_exchanges_are_transient() {
    for (cause, transient) in [
        (ProtocolError::HandshakeIncomplete, true),
        (ProtocolError::ResetWithoutClosingHandshake, true),
        (ProtocolError::InvalidCloseSequence, false),
        (ProtocolError::WrongHttpVersion, false),
    ] {
        let error = WebSocketError::Protocol(cause);
        let detail = error.source().unwrap().to_string();
        assert!(!error.to_string().contains(&detail), "{error:?}");
        assert_eq!(error.is_transient(), transient, "{error:?}");
    }
}
