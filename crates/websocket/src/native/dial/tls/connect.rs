//! Negotiates TLS on a TCP stream and maps handshake failures to I/O errors.

use std::{error::Error, io};

use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream};

use super::ConfigSource;

// Starts TLS on `stream` with the configuration from `source`. The certificate of the server must
// be valid for `host`, which is a name or an IP address. A failure of rustls and a panic while the
// configuration is built have the kind `InvalidData`.
pub async fn connect(
    stream: TcpStream,
    host: &str,
    source: ConfigSource,
) -> io::Result<TlsStream<TcpStream>> {
    let name = ServerName::try_from(host.to_owned())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let config = source.load().await.map_err(tls_failure)?;

    // tokio-rustls gives the kind `Other` to a failure of rustls that keeps a handshake from
    // starting.
    TlsConnector::from(config)
        .connect(name, stream)
        .await
        .map_err(|error| match error.downcast::<rustls::Error>() {
            Ok(failure) => tls_failure(failure),
            Err(error) => error,
        })
}

// Returns an I/O error of the kind `InvalidData`, which `WebSocketError` counts as a lasting
// failure.
fn tls_failure(cause: impl Into<Box<dyn Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, cause)
}
