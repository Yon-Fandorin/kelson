use std::{future::poll_fn, io, pin::pin, rc::Rc, sync::Arc, task::Poll};

use web_sys::WebSocket as BrowserSocket;

use super::{
    connection::Connection,
    events::{Events, update},
    output::fits_output,
    timer::sleep,
};
#[cfg(feature = "json")]
use crate::json;
use crate::{WebSocketError, close_reason::close_reason};

// The browser has no event that announces space in the send buffer.
const DRAIN_INTERVAL_MS: i32 = 10;

/// The sending half of a browser [`WebSocket`](crate::WebSocket).
#[derive(Debug)]
pub struct WebSocketSender(Rc<Connection>);

pub fn sender(connection: Rc<Connection>) -> WebSocketSender {
    WebSocketSender(connection)
}

impl WebSocketSender {
    /// Returns the number of messages already waiting for the receiver.
    #[doc(hidden)]
    pub fn queued_messages(&self) -> usize {
        self.0.events.borrow().queued()
    }

    /// Waits for room in the browser's buffer and queues one text message.
    /// The buffer allowance is 4 MiB or the message limit, whichever is larger.
    /// You can cancel the wait. Success means the browser accepted the message.
    ///
    /// # Errors
    ///
    /// If the text exceeds the message limit, this method returns
    /// [`WebSocketError::SendTooLarge`] without writing anything and leaves
    /// the connection usable. All other errors end the connection.
    /// These include [`WebSocketError::Closed`] if the socket is already ending
    /// and an I/O error if the browser refuses to send. The receiver can still
    /// read queued input.
    pub async fn send_text(&mut self, text: impl Into<String>) -> Result<(), WebSocketError> {
        self.check_open()?;
        let text = text.into();
        if text.len() > self.0.limit {
            return Err(WebSocketError::SendTooLarge);
        }

        self.send(&text).await
    }

    /// Serializes a JSON value within the limit and sends the resulting text.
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
        self.check_open()?;
        let text = json::encode(value, self.0.limit)?;

        self.send(&text).await
    }

    fn check_open(&self) -> Result<(), WebSocketError> {
        if self.0.events.borrow().ended() || self.0.socket.ready_state() != BrowserSocket::OPEN {
            return Err(WebSocketError::Closed);
        }

        Ok(())
    }

    async fn send(&self, text: &str) -> Result<(), WebSocketError> {
        loop {
            self.check_open()?;
            if fits_output(self.0.socket.buffered_amount(), text.len(), self.0.limit) {
                break;
            }

            let mut delay = pin!(sleep(DRAIN_INTERVAL_MS));
            poll_fn(|cx| {
                if self.0.events.borrow_mut().poll_end(cx).is_ready() {
                    return Poll::Ready(());
                }

                delay.as_mut().poll(cx)
            })
            .await;
        }

        self.0.socket.send_with_str(text).map_err(|_| {
            let error = aborted();
            update(&self.0.events, |events| events.finish(error.clone()));
            self.0.socket.set_onmessage(None);
            let _ = self.0.socket.close();
            error
        })
    }

    /// Discards unread input and waits for a clean close event. Set an application deadline.
    ///
    /// # Errors
    ///
    /// Returns [`WebSocketError::Closed`] if the socket is already ending
    /// or an I/O error if the browser cannot complete the handshake.
    pub async fn close(self) -> Result<(), WebSocketError> {
        self.close_inner(None).await
    }

    /// Closes with code 1000 or 3000 through 4999 and up to 123 UTF-8 bytes of reason.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::close`] or [`WebSocketError::InvalidCloseCode`].
    /// A disallowed code ends the connection without sending that code.
    pub async fn close_with(self, code: u16, reason: &str) -> Result<(), WebSocketError> {
        self.close_inner(Some((code, reason))).await
    }

    async fn close_inner(self, status: Option<(u16, &str)>) -> Result<(), WebSocketError> {
        self.check_open()?;
        let connection = &self.0;
        connection.socket.set_onmessage(None);
        update(&connection.events, Events::start_close);
        match status {
            None => connection.socket.close(),
            Some((code @ (1000 | 3000..=4999), reason)) => connection
                .socket
                .close_with_code_and_reason(code, close_reason(reason)),
            Some((code, _)) => {
                let _ = connection.socket.close();
                return Err(WebSocketError::InvalidCloseCode(code));
            },
        }
        .map_err(|_| aborted())?;

        poll_fn(|cx| connection.events.borrow_mut().poll_end(cx)).await
    }
}

fn aborted() -> WebSocketError {
    WebSocketError::Io(Arc::new(io::ErrorKind::ConnectionAborted.into()))
}
