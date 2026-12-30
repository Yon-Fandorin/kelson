//! Opens a TCP or TLS connection and upgrades it to a WebSocket.

use std::{io, sync::Arc, time::Duration};

#[cfg(feature = "rustls")]
use rustls::ClientConfig;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::lookup_host,
};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, stream::Mode};

#[cfg(feature = "rustls")]
use super::tls;
use super::{
    super::{failure::sanitize, handshake, socket::from_connection},
    client_stream,
    destination::destination,
    tcp,
};
use crate::{ClientStream, MAX_MESSAGE_SIZE, WebSocket, WebSocketError, message};

/// Connects to a `ws://` or `wss://` URL using the default [`Connector`].
///
/// Pass a [`ClientRequestBuilder`](crate::tungstenite::ClientRequestBuilder)
/// to add headers. Credentials in the URL do not set an Authorization header.
/// The connector adds no Origin header and follows no redirects.
///
/// # Errors
///
/// Returns the errors of [`Connector::connect`].
///
/// # Panics
///
/// Requires a Tokio runtime with I/O and time enabled.
pub async fn connect(
    request: impl IntoClientRequest,
) -> Result<WebSocket<ClientStream>, WebSocketError> {
    Connector::default().connect(request).await
}

/// Settings for an outgoing WebSocket. The default permits plaintext only on loopback.
#[derive(Clone, Debug)]
pub struct Connector {
    limit: usize,
    allow_plaintext: bool,
    keep_alive: Option<Duration>,
    // `None` refuses `wss://` URLs.
    #[cfg(feature = "rustls")]
    tls_config: Option<tls::ConfigSource>,
}

impl Default for Connector {
    fn default() -> Self {
        Self {
            limit: MAX_MESSAGE_SIZE,
            allow_plaintext: false,
            keep_alive: None,
            #[cfg(feature = "tls")]
            tls_config: Some(tls::ConfigSource::Builder(tls::platform_config)),
            #[cfg(all(feature = "rustls", not(feature = "tls")))]
            tls_config: None,
        }
    }
}

impl Connector {
    /// Limits both directions in UTF-8 bytes. Zero permits only empty messages.
    /// [`WebSocket::message_limit`] returns the effective limit.
    #[must_use]
    pub fn max_message_size(mut self, bytes: usize) -> Self {
        self.limit = message::limit(bytes);
        self
    }

    /// Permits unencrypted `ws://` connections to addresses outside loopback.
    #[must_use]
    pub fn allow_plaintext(mut self) -> Self {
        self.allow_plaintext = true;
        self
    }

    /// Enables [`WebSocket::keep_alive_timeout`] after the upgrade.
    #[must_use]
    pub fn keep_alive_timeout(mut self, limit: Duration) -> Self {
        self.keep_alive = Some(limit);
        self
    }

    /// Sets the TLS configuration for `wss://` URLs opened by [`Self::connect`], for example
    /// to trust a private CA or present a client certificate. With `tls`, `config` replaces
    /// the operating system's certificate checks.
    ///
    /// [`Self::connect_stream`] ignores `config` and does not encrypt the stream.
    ///
    /// The `rustls` feature leaves the choice of crypto provider to you. Enable one on your
    /// `rustls` dependency and pass it to [`ClientConfig::builder_with_provider`].
    ///
    /// The server name is still the host name or IP address of the URL. If the server selects
    /// `h2` from the ALPN protocols in `config`, the HTTP/1.1 upgrade fails.
    #[cfg(feature = "rustls")]
    #[must_use]
    pub fn tls_config(mut self, config: Arc<ClientConfig>) -> Self {
        self.tls_config = Some(tls::ConfigSource::Application(config));
        self
    }

    /// Tries each resolved address in turn with a five-second TCP deadline per address.
    /// Set an overall deadline to bound DNS, TLS and the HTTP upgrade as well.
    ///
    /// Secure URLs need `tls` or `rustls` with `tls_config`. With `tls` and no such
    /// configuration, the operating system's trust policy applies to the URL's host name or IP
    /// address, and the connector uses the application's default rustls provider or aws-lc-rs
    /// without installing a global provider.
    ///
    /// # Errors
    ///
    /// Returns [`WebSocketError::PlaintextNotAllowed`] if any address for a plaintext
    /// URL is outside loopback unless [`Self::allow_plaintext`] is set. Also reports
    /// invalid URLs, a `wss://` URL without TLS settings, connection failures and upgrade errors.
    ///
    /// # Panics
    ///
    /// Requires a Tokio runtime with I/O and time enabled.
    pub async fn connect(
        self,
        request: impl IntoClientRequest,
    ) -> Result<WebSocket<ClientStream>, WebSocketError> {
        let request = request.into_client_request().map_err(sanitize)?;
        #[cfg(feature = "rustls")]
        let can_secure = self.tls_config.is_some();
        #[cfg(not(feature = "rustls"))]
        let can_secure = false;
        let (mode, host, port) = destination(request.uri(), can_secure)?;
        let addresses: Vec<_> = lookup_host((host, port))
            .await
            .map_err(connect_error)?
            .collect();
        if matches!(mode, Mode::Plain) && !self.allow_plaintext && !tcp::all_loopback(&addresses) {
            return Err(WebSocketError::PlaintextNotAllowed);
        }

        let stream = tcp::connect_first(&addresses, tcp::connect_address)
            .await
            .map_err(connect_error)?;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if self.keep_alive.is_some() {
            tcp::limit_unsent_output(&stream);
        }

        #[cfg(feature = "rustls")]
        if matches!(mode, Mode::Tls) {
            // `destination` has refused a `wss://` URL of a connector without a configuration.
            let source = self
                .tls_config
                .clone()
                .ok_or(WebSocketError::TlsNotConfigured)?;
            let stream = tls::connect(stream, host, source)
                .await
                .map_err(connect_error)?;
            // TLS 1.3 can report a client certificate refusal during the HTTP upgrade.
            return self
                .connect_stream(client_stream::secure(stream), request)
                .await
                .map_err(|error| match error {
                    WebSocketError::Io(cause) if cause.kind() == io::ErrorKind::InvalidData => {
                        WebSocketError::Connect(cause)
                    },
                    other => other,
                });
        }

        self.connect_stream(client_stream::plain(stream), request)
            .await
    }

    /// Upgrades a stream that the application has already connected and secured.
    /// This skips DNS, plaintext checks and TLS even for a `wss://` request.
    /// Set TCP options and the handshake deadline in the application.
    ///
    /// # Errors
    ///
    /// Reports an invalid request, an I/O failure or a failed upgrade.
    ///
    /// # Panics
    ///
    /// Keep-alive requires a Tokio runtime with time enabled.
    pub async fn connect_stream<S: AsyncRead + AsyncWrite + Unpin>(
        self,
        stream: S,
        request: impl IntoClientRequest,
    ) -> Result<WebSocket<S>, WebSocketError> {
        let connection = handshake::connect(stream, request, self.limit).await?;
        let socket = from_connection(connection);
        Ok(match self.keep_alive {
            Some(limit) => socket.keep_alive_timeout(limit),
            None => socket,
        })
    }
}

fn connect_error(error: io::Error) -> WebSocketError {
    WebSocketError::Connect(Arc::new(error))
}

#[cfg(test)]
mod tests;
