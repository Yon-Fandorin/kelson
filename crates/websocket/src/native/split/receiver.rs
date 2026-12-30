use std::{fmt, sync::Arc};

#[cfg(feature = "json")]
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncWrite};

use super::operation::{Direction, Operation, Shared};
#[cfg(feature = "json")]
use crate::json;
use crate::{WebSocketError, native::receive::receive};

/// Receiving half of a [`WebSocket`](crate::WebSocket). Dropping it leaves the sender free to send
/// or close, but no task reads or answers pings in the background.
pub struct WebSocketReceiver<S> {
    shared: Arc<Shared<S>>,
    peer_close_code: Option<u16>,
}

pub fn receiver<S>(shared: Arc<Shared<S>>, peer_close_code: Option<u16>) -> WebSocketReceiver<S> {
    WebSocketReceiver {
        shared,
        peer_close_code,
    }
}

impl<S> WebSocketReceiver<S> {
    /// Returns the status code from the peer's close frame, if it included one.
    /// Returns `None` until that frame has been read. A code read before the
    /// socket was split is kept.
    ///
    /// ```
    /// # use kelson_websocket::{WebSocketError, WebSocketReceiver};
    /// # async fn read(mut rx: WebSocketReceiver<tokio::io::DuplexStream>) -> Result<(), WebSocketError> {
    /// if rx.recv_text().await?.is_none() {
    ///     let code = rx.peer_close_code();
    /// }
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn peer_close_code(&self) -> Option<u16> {
        self.peer_close_code
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> WebSocketReceiver<S> {
    /// Reads the next text message as a JSON value of the requested type.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::recv_text`] or [`WebSocketError::Decode`]
    /// for a type or syntax error. A decode error consumes only that message.
    #[cfg(feature = "json")]
    pub async fn recv_json<T: DeserializeOwned>(&mut self) -> Result<Option<T>, WebSocketError> {
        json::decode(self.recv_text().await?)
    }

    /// Reads one message and answers control frames as in
    /// [`WebSocket::recv_text`](crate::WebSocket::recv_text). A blocked send does not stop the
    /// receiver from reading. If a send fails while writing a message, the
    /// receiver delivers complete messages from the WebSocket buffer and at most one immediately
    /// available read. It then returns [`WebSocketError::Closed`] without waiting for input or
    /// sending control frames. A keep-alive timeout discards buffered input.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`WebSocket::recv_text`](crate::WebSocket::recv_text). Binary errors
    /// consume only that message. If the peer closes during a send, that send reports a
    /// failed close reply. If cancelled after the failure, it leaves the error
    /// for the next call.
    /// Cancelling a wait for input preserves progress. Cancelling a close reply
    /// closes both halves.
    pub async fn recv_text(&mut self) -> Result<Option<String>, WebSocketError> {
        let mut read = Operation::new(&self.shared, Direction::Receive);

        receive(|cx| {
            read.poll(cx, |state, cx| {
                state.poll_recv(cx, &mut self.peer_close_code)
            })
        })
        .await
    }
}

impl<S> fmt::Debug for WebSocketReceiver<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSocketReceiver").finish_non_exhaustive()
    }
}
