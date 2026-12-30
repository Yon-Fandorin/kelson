//! Starts a local driver for a browser WebSocket.

use std::io;

use tokio::sync::mpsc;
use wasm_bindgen_futures::spawn_local;

use super::settings::Settings;
use crate::{
    Connection, ConnectionBuilder, MessageLimit, connection::Session, websocket::WebSocket,
};

impl Connection {
    /// Starts a JSON-RPC connection on an open browser WebSocket.
    /// The browser event loop drives the connection until it ends.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] if the socket's message limit is zero.
    pub fn from_websocket(socket: WebSocket) -> io::Result<Self> {
        Self::builder().build_from_websocket(socket)
    }
}

impl ConnectionBuilder {
    /// Starts a local driver with the socket's message limit and this builder's settings.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Connection::from_websocket`].
    pub fn build_from_websocket(self, socket: WebSocket) -> io::Result<Connection> {
        let mut settings = Settings::from(self);
        settings.limits.message = MessageLimit::new(socket.message_limit())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;

        let (request, closing) = mpsc::channel(1);
        let (mut session, driver) = Session::detached(settings.limits, move |driver| {
            driver.browser(socket, settings.allow_missing_jsonrpc, closing)
        });
        session.close_request = Some(request);
        spawn_local(driver);

        Ok(session.into_connection())
    }
}
