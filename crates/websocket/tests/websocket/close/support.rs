use kelson_websocket::{
    WebSocketError,
    tungstenite::{
        error::ProtocolError,
        protocol::{CloseFrame, frame::coding::CloseCode},
    },
};

pub fn maximum_close() -> CloseFrame {
    CloseFrame {
        code: CloseCode::Normal,
        reason: "x".repeat(123).into(),
    }
}

// Returns whether `error` reports a connection that ended without a close handshake.
pub fn is_reset_without_close(error: &WebSocketError) -> bool {
    matches!(
        error,
        WebSocketError::Protocol(ProtocolError::ResetWithoutClosingHandshake)
    )
}
