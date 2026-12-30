use std::{future::poll_fn, rc::Rc};

#[cfg(feature = "json")]
use serde::de::DeserializeOwned;

use super::connection::Connection;
use crate::WebSocketError;
#[cfg(feature = "json")]
use crate::json;

/// The receiving half of a browser [`WebSocket`](crate::WebSocket).
#[derive(Debug)]
pub struct WebSocketReceiver(Rc<Connection>);

pub fn receiver(connection: Rc<Connection>) -> WebSocketReceiver {
    WebSocketReceiver(connection)
}

impl WebSocketReceiver {
    /// Returns the peer's close code. The browser's 1005 and 1006 mean no code.
    #[must_use]
    pub fn peer_close_code(&self) -> Option<u16> {
        self.0.events.borrow().peer_close_code
    }

    /// Reads one text message, then reports a clean close once as `None`.
    /// The queue holds up to 1,024 messages and 64 MiB of text. A larger
    /// message limit raises the byte budget to that limit.
    ///
    /// # Errors
    ///
    /// A binary message returns [`WebSocketError::Binary`] and consumes one slot.
    /// Overflow, an oversized message or a lost connection is reported after
    /// earlier messages. Further reads return [`WebSocketError::Closed`].
    pub async fn recv_text(&mut self) -> Result<Option<String>, WebSocketError> {
        poll_fn(|cx| self.0.events.borrow_mut().poll_message(cx)).await
    }

    /// Reads one text message as a JSON value of the requested type.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::recv_text`] or [`WebSocketError::Decode`].
    /// A decode error consumes just the current message.
    #[cfg(feature = "json")]
    pub async fn recv_json<T: DeserializeOwned>(&mut self) -> Result<Option<T>, WebSocketError> {
        json::decode(self.recv_text().await?)
    }
}

impl Drop for WebSocketReceiver {
    fn drop(&mut self) {
        self.0.socket.set_onmessage(None);
        self.0.events.borrow_mut().drop_receiver();
    }
}
