use std::rc::Rc;

#[cfg(feature = "json")]
use serde::de::DeserializeOwned;

use super::{
    connection::Connection,
    receiver::{self, WebSocketReceiver},
    sender::{self, WebSocketSender},
};
use crate::WebSocketError;

/// A browser WebSocket. Dropping the last handle detaches all handlers and requests a close.
#[derive(Debug)]
pub struct WebSocket {
    sender: WebSocketSender,
    receiver: WebSocketReceiver,
    limit: usize,
}

impl WebSocket {
    /// Returns the limit in UTF-8 bytes per message, capped at `isize::MAX as usize - 128 * 1024`.
    #[must_use]
    pub fn message_limit(&self) -> usize {
        self.limit
    }

    /// Splits the socket into two handles for the current browser thread.
    /// Dropping an idle half leaves the other half usable. Dropping the receiver
    /// discards queued messages and stops accepting new ones.
    pub fn split(self) -> (WebSocketSender, WebSocketReceiver) {
        (self.sender, self.receiver)
    }

    /// Returns the peer's close code when the browser supplied one.
    #[must_use]
    pub fn peer_close_code(&self) -> Option<u16> {
        self.receiver.peer_close_code()
    }

    /// Reads one text message, or `None` once after a clean close.
    /// Cancelling the wait leaves the next message in place.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`WebSocketReceiver::recv_text`].
    pub async fn recv_text(&mut self) -> Result<Option<String>, WebSocketError> {
        self.receiver.recv_text().await
    }

    /// Reads the next message as the requested JSON type.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`WebSocketReceiver::recv_json`].
    #[cfg(feature = "json")]
    pub async fn recv_json<T: DeserializeOwned>(&mut self) -> Result<Option<T>, WebSocketError> {
        self.receiver.recv_json().await
    }

    /// Waits for room and hands one text message to the browser.
    ///
    /// # Errors
    ///
    /// If the text exceeds the message limit, this method returns
    /// [`WebSocketError::SendTooLarge`] without writing anything and leaves
    /// the connection usable. All other errors end the connection.
    pub async fn send_text(&mut self, text: impl Into<String>) -> Result<(), WebSocketError> {
        self.sender.send_text(text).await
    }

    /// Serializes one JSON value and sends it as text.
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
        self.sender.send_json(value).await
    }

    /// Requests a close without a code and waits for the close event.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`WebSocketSender::close`].
    pub async fn close(self) -> Result<(), WebSocketError> {
        self.sender.close().await
    }

    /// Sends a code and reason and waits for the close event.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`WebSocketSender::close_with`].
    pub async fn close_with(self, code: u16, reason: &str) -> Result<(), WebSocketError> {
        self.sender.close_with(code, reason).await
    }
}

pub async fn open(url: &str, limit: usize) -> Result<WebSocket, WebSocketError> {
    let connection = Connection::open(url, limit).await?;

    Ok(WebSocket {
        sender: sender::sender(Rc::clone(&connection)),
        receiver: receiver::receiver(connection),
        limit,
    })
}
