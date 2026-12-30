//! Resolves the WebSocket mode, host and port from a URL.

use std::{io, sync::Arc};

use tokio_tungstenite::tungstenite::{client::uri_mode, http::Uri, stream::Mode};

use crate::WebSocketError;

// The ports of a `ws://` and a `wss://` URL that name none.
const WS_PORT: u16 = 80;
const WSS_PORT: u16 = 443;

// Returns the mode of a WebSocket URL, its host without IPv6 brackets and its port. A `wss://`
// URL is refused unless the caller `can_secure` the connection.
pub fn destination(uri: &Uri, can_secure: bool) -> Result<(Mode, &str, u16), WebSocketError> {
    let mode = uri_mode(uri).map_err(|_| WebSocketError::InvalidUrl)?;
    let default_port = match mode {
        Mode::Plain => WS_PORT,
        Mode::Tls if can_secure => WSS_PORT,
        Mode::Tls => return Err(WebSocketError::TlsNotConfigured),
    };

    let authority = uri.authority().ok_or(WebSocketError::InvalidUrl)?;
    let host = authority.host();
    let unbracketed = host.trim_matches(['[', ']']);
    if unbracketed.is_empty() {
        return Err(WebSocketError::InvalidUrl);
    }

    let text = authority.as_str();
    let after_user = text.rsplit_once('@').map_or(text, |(_, rest)| rest);
    // `Uri` reports a port that is not a number up to 65535 as missing, so only an authority
    // without any port gets the default.
    let port = match authority.port_u16() {
        Some(port) => port,
        None if after_user == host => default_port,
        None => {
            let error = io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid port in the WebSocket URL",
            );

            return Err(WebSocketError::Connect(Arc::new(error)));
        },
    };

    Ok((mode, unbracketed, port))
}

#[cfg(test)]
mod tests;
