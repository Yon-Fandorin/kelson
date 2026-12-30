use super::socket::{WebSocket, open};
use crate::{MAX_MESSAGE_SIZE, WebSocketError, message};

/// Opens a browser WebSocket with the default message limit.
///
/// # Errors
///
/// Returns the errors of [`Connector::connect`].
pub async fn connect(url: &str) -> Result<WebSocket, WebSocketError> {
    Connector::default().connect(url).await
}

/// Settings for an outgoing browser WebSocket.
#[derive(Clone, Debug)]
pub struct Connector {
    limit: usize,
}

impl Default for Connector {
    fn default() -> Self {
        Self {
            limit: MAX_MESSAGE_SIZE,
        }
    }
}

impl Connector {
    /// Limits both directions in UTF-8 bytes. Zero permits only empty messages.
    #[must_use]
    pub fn max_message_size(mut self, bytes: usize) -> Self {
        self.limit = message::limit(bytes);
        self
    }

    /// Waits for the browser's open event. Cancelling the wait closes the socket.
    ///
    /// Use `wss://` for remote hosts. The browser handles certificates, cookies and
    /// Origin. It does not apply the native connector's loopback check.
    ///
    /// # Errors
    ///
    /// Returns [`WebSocketError::Connect`] with `InvalidInput` for a rejected URL
    /// or `ConnectionAborted` if the connection does not open.
    pub async fn connect(self, url: &str) -> Result<WebSocket, WebSocketError> {
        open(url, self.limit).await
    }
}
