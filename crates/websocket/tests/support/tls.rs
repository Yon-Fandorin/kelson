//! TLS fixtures for the WebSocket `Connector` and public client tests.

use std::{io, sync::Arc, time::Duration};

use rustls::{
    ClientConfig, RootCertStore, ServerConfig, SupportedProtocolVersion,
    crypto::{CryptoProvider, aws_lc_rs},
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
    version::TLS13,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

use crate::{WebSocket, WebSocketError};

// Far longer than a handshake on this machine, so that only a hang reaches it.
pub const TEST_LIMIT: Duration = Duration::from_secs(20);

// The certificate and key that a server or client shows.
#[derive(Clone, Copy)]
pub struct Identity {
    pub certificate: &'static str,
    pub key: &'static str,
}

pub const SERVER: Identity = Identity {
    certificate: include_str!("certs/server.pem"),
    key: include_str!("certs/server.key"),
};

pub const OTHER_NAME: Identity = Identity {
    certificate: include_str!("certs/other.pem"),
    key: include_str!("certs/other.key"),
};

// Echoes one text message.
pub async fn answer(socket: &mut WebSocket<TlsStream<TcpStream>>) {
    let message = socket.recv_text().await.unwrap().unwrap();
    socket.send_text(message).await.unwrap();
}

pub async fn accept_tls(
    listener: &TcpListener,
    config: Arc<ServerConfig>,
) -> io::Result<TlsStream<TcpStream>> {
    let (stream, _) = listener.accept().await?;

    TlsAcceptor::from(config).accept(stream).await
}

// Returns the TLS failure behind `error`, which must be one that another attempt meets again.
pub fn lasting_tls_failure(error: &WebSocketError) -> &rustls::Error {
    assert!(!error.is_transient(), "{error:?}");
    let WebSocketError::Connect(cause) = error else {
        panic!("{error:?}")
    };
    assert_eq!(cause.kind(), io::ErrorKind::InvalidData, "{error:?}");

    cause
        .get_ref()
        .and_then(|source| source.downcast_ref())
        .expect("a TLS error")
}

pub fn test_ca_config() -> Result<ClientConfig, rustls::Error> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_root_certificates(test_roots())
        .with_no_client_auth();

    Ok(config)
}

pub fn server_config(identity: Identity) -> Arc<ServerConfig> {
    server_config_of(&TLS13, identity)
}

pub fn server_config_of(
    version: &'static SupportedProtocolVersion,
    identity: Identity,
) -> Arc<ServerConfig> {
    let config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate(identity)], key(identity))
        .unwrap();

    Arc::new(config)
}

// Returns a server configuration that requires a certificate from the test CA.
pub fn mutual_server_config(version: &'static SupportedProtocolVersion) -> Arc<ServerConfig> {
    let clients = WebPkiClientVerifier::builder_with_provider(Arc::new(test_roots()), provider())
        .build()
        .unwrap();
    let config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[version])
        .unwrap()
        .with_client_cert_verifier(clients)
        .with_single_cert(vec![certificate(SERVER)], key(SERVER))
        .unwrap();

    Arc::new(config)
}

pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

pub fn test_roots() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let ca = CertificateDer::from_pem_slice(include_bytes!("certs/ca.pem")).unwrap();
    roots.add(ca).unwrap();

    roots
}

pub fn certificate(identity: Identity) -> CertificateDer<'static> {
    CertificateDer::from_pem_slice(identity.certificate.as_bytes()).unwrap()
}

pub fn key(identity: Identity) -> PrivateKeyDer<'static> {
    PrivateKeyDer::from_pem_slice(identity.key.as_bytes()).unwrap()
}
