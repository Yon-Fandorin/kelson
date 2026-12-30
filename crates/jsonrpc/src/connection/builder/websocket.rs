//! Starts a connection and its driver on an upgraded WebSocket.

use std::io;

use tokio::{
    io::{AsyncRead, AsyncWrite},
    runtime::Handle,
    sync::mpsc,
};

use super::settings::Settings;
use crate::{
    Connection, ConnectionBuilder, MessageLimit, connection::Session, websocket::WebSocket,
};

impl Connection {
    /// Starts a connection on an open WebSocket with its message and keep-alive limits.
    /// The caller chooses and authenticates the peer.
    ///
    /// # Errors
    ///
    /// Returns an I/O error outside a Tokio runtime or [`io::ErrorKind::InvalidInput`]
    /// if the socket's message limit is zero.
    pub fn from_websocket<S>(socket: WebSocket<S>) -> io::Result<Self>
    where
        S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        Self::builder().build_from_websocket(socket)
    }
}

impl ConnectionBuilder {
    /// Starts a connection using the socket's limits and the builder's JSON-RPC settings.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Connection::from_websocket`].
    pub fn build_from_websocket<S>(self, socket: WebSocket<S>) -> io::Result<Connection>
    where
        S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        let mut settings = Settings::from(self);
        let runtime = Handle::try_current().map_err(io::Error::other)?;
        settings.limits.message = MessageLimit::new(socket.message_limit())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        settings.limits.wait_when_full = false;

        let (request, closing) = mpsc::channel(1);
        let mut session = Session::start(&runtime, settings.limits, move |driver| async move {
            driver
                .websocket(socket, settings.allow_missing_jsonrpc, closing)
                .await;

            Ok(None)
        });

        session.close_request = Some(request);

        Ok(session.into_connection())
    }
}
