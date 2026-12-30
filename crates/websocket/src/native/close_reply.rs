//! Flushes the reply to a close frame sent by the peer.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};

use futures_util::SinkExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::{Error as TransportError, protocol::Role};

use super::{
    failure::sanitize,
    keep_alive::{KeepAlive, Phase, poll_watch},
    stream::Socket,
};
use crate::WebSocketError;

// Both roles flush the WebSocket first. Only the server then flushes the transport separately.
pub enum CloseReply {
    WebSocket,
    Transport,
}

impl CloseReply {
    pub fn poll<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        socket: &mut Socket<S>,
        keep_alive: Option<&mut KeepAlive>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), WebSocketError>> {
        let result = ready!(poll_watch(
            keep_alive,
            socket,
            cx,
            Phase::Closing,
            |socket, cx| {
                if matches!(self, Self::WebSocket) {
                    ready!(socket.poll_flush_unpin(cx))?;
                    // Tungstenite can treat a reset as a successful closure.
                    if socket.get_ref().was_reset() {
                        return Poll::Ready(Err(TransportError::Io(
                            io::ErrorKind::ConnectionReset.into(),
                        )));
                    }

                    // Tungstenite flushes the transport on the client. On the server it
                    // reports closure as soon as it has written the reply.
                    if socket.get_ref().role == Role::Client {
                        return Poll::Ready(Ok(()));
                    }

                    *self = Self::Transport;
                }

                Pin::new(socket.get_mut())
                    .poll_flush(cx)
                    .map_err(TransportError::Io)
            }
        ))?;

        Poll::Ready(result.map_err(sanitize))
    }
}
