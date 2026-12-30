//! Tries to tell the peer why its input ended the connection.

use futures_util::FutureExt;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    task::coop::unconstrained,
};
use tokio_tungstenite::tungstenite::{
    Error as TransportError,
    error::ProtocolError,
    protocol::{CloseFrame, frame::coding::CloseCode},
};

use super::connection::Connection;

pub fn try_close_on_error<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut Connection<S>,
    error: &TransportError,
) {
    let code = match error {
        TransportError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => return,
        TransportError::Protocol(_) => CloseCode::Protocol,
        TransportError::Utf8(_) => CloseCode::Invalid,
        TransportError::Capacity(_) => CloseCode::Size,
        _ => return,
    };

    // Keep a partial send and any pongs ahead of the close. Never wait for room or
    // replace the read error with a write error.
    if let Ok(mut socket) = ws.take_socket() {
        let close = CloseFrame {
            code,
            reason: Default::default(),
        };
        // A used-up task budget must not pass for a full transport.
        let _ = unconstrained(socket.close(Some(close))).now_or_never();
    }
}
