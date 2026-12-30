use std::io;

use tokio::{
    io::{AsyncRead, AsyncWrite},
    runtime::Handle,
};

use super::settings::Settings;
use crate::{Connection, ConnectionBuilder, connection::Session};

impl Connection {
    /// Starts a plain JSON-RPC connection over dedicated NDJSON streams with
    /// the default message limit.
    ///
    /// # Errors
    ///
    /// Returns an I/O error outside a Tokio runtime.
    pub fn from_io<R, W>(reader: R, writer: W) -> io::Result<Self>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::builder().build_from_io(reader, writer)
    }
}

impl ConnectionBuilder {
    /// Starts a plain JSON-RPC connection over dedicated NDJSON streams.
    ///
    /// # Errors
    ///
    /// Returns an I/O error outside a Tokio runtime.
    pub fn build_from_io<R, W>(self, reader: R, writer: W) -> io::Result<Connection>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let runtime = Handle::try_current().map_err(io::Error::other)?;
        let settings = Settings::from(self);
        let session = Session::start(&runtime, settings.limits, move |driver| async move {
            driver
                .ndjson(
                    reader,
                    writer,
                    settings.allow_missing_jsonrpc,
                    settings.inspect_lines,
                )
                .await;

            Ok(None)
        });

        Ok(session.into_connection())
    }
}
