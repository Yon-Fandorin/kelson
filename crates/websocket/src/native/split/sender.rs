use std::{fmt, future::poll_fn, sync::Arc};

use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::Message as Frame;

use super::{
    operation::{Direction, Operation, Shared},
    receiver::{WebSocketReceiver, receiver},
    state::State,
};
#[cfg(feature = "json")]
use crate::json;
use crate::{
    WebSocketError,
    native::{close::close, connection::Connection, send::text_frame},
};

/// Sending half of a [`WebSocket`](crate::WebSocket). Dropping an idle sender leaves the receiver
/// free to read and answer control frames.
pub struct WebSocketSender<S>(Arc<Shared<S>>);

pub fn split<S>(connection: Connection<S>) -> (WebSocketSender<S>, WebSocketReceiver<S>) {
    let code = connection.peer_close_code;
    let shared = Arc::new(Shared::new(State::new(connection)));

    (WebSocketSender(Arc::clone(&shared)), receiver(shared, code))
}

impl<S: AsyncRead + AsyncWrite + Unpin> WebSocketSender<S> {
    /// Serializes one JSON value within the message limit and sends it as text.
    ///
    /// # Errors
    ///
    /// If the JSON exceeds the message limit ([`WebSocketError::SendTooLarge`])
    /// or serialization fails ([`WebSocketError::Encode`]), this method writes
    /// nothing and leaves the connection usable. All other errors end the connection.
    #[cfg(feature = "json")]
    pub async fn send_json<T: serde::Serialize + ?Sized>(
        &mut self,
        value: &T,
    ) -> Result<(), WebSocketError> {
        let limit = self.send_limit().await?;
        let text = json::encode(value, limit)?;

        self.send_frame(Frame::text(text)).await
    }

    /// Sends and flushes one text message while the receiver can read.
    ///
    /// Earlier pongs go out first. The send also waits for the transport to
    /// flush the reply to the first ping read during the send. Of any further
    /// replies only the latest is kept. The send tries it once and leaves any
    /// unfinished write or flush to the next I/O.
    ///
    /// # Errors
    ///
    /// If the text exceeds the message limit, this method returns
    /// [`WebSocketError::SendTooLarge`] without writing anything and leaves
    /// the connection usable. All other errors end the connection.
    ///
    /// A peer close interrupts a send with [`WebSocketError::Closed`] or the error writing the
    /// close reply. Cancelling a send that has started writing closes both halves.
    /// The peer may already have received the message. A send that starts after
    /// the close frame writes no message and can be cancelled. It only helps to
    /// finish the reply.
    pub async fn send_text(&mut self, text: impl Into<String>) -> Result<(), WebSocketError> {
        let limit = self.send_limit().await?;
        let frame = text_frame(text.into(), limit)?;

        self.send_frame(frame).await
    }

    // Helps finish a peer close even if the caller has paused the receive future.
    async fn send_limit(&self) -> Result<usize, WebSocketError> {
        let mut send = Operation::new(&self.0, Direction::Send);

        poll_fn(|cx| send.poll(cx, State::poll_open)).await
    }

    async fn send_frame(&mut self, frame: Frame) -> Result<(), WebSocketError> {
        let mut frame = Some(frame);
        let mut send = Operation::new(&self.0, Direction::Send);

        poll_fn(|cx| send.poll(cx, |state, cx| state.poll_send(cx, &mut frame))).await
    }

    /// Takes over both directions and finishes the handshake as in
    /// [`WebSocket::close`](crate::WebSocket::close). The receiver wakes with
    /// [`WebSocketError::Closed`]. Set a deadline in case the peer never replies.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`WebSocket::close`](crate::WebSocket::close). If the receiver is
    /// already answering a peer close, it keeps the socket and this returns
    /// [`WebSocketError::Closed`].
    pub async fn close(self) -> Result<(), WebSocketError> {
        self.close_inner(None).await
    }

    /// Takes over both directions as in [`Self::close`], sending a status code and a reason.
    /// The reason is truncated at a UTF-8 character boundary to fit 123 bytes.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`WebSocket::close_with`](crate::WebSocket::close_with). A reply to a
    /// peer close already in progress takes precedence and this returns [`WebSocketError::Closed`].
    pub async fn close_with(self, code: u16, reason: &str) -> Result<(), WebSocketError> {
        self.close_inner(Some((code, reason))).await
    }

    async fn close_inner(self, status: Option<(u16, &str)>) -> Result<(), WebSocketError> {
        let (socket, keep_alive) = self.0.take_for_close()?;

        close(socket, keep_alive, status).await
    }
}

impl<S> fmt::Debug for WebSocketSender<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSocketSender").finish_non_exhaustive()
    }
}
