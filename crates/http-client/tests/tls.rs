//! Checks HTTPS with the TLS settings of the application.

#![cfg(test)]

use std::sync::Arc;

use h2::server;
use kelson_http_client::{
    Auth, HttpClient, SecretString,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        crypto::aws_lc_rs::default_provider,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;

const CA: &[u8] = include_bytes!("../../websocket/tests/support/certs/ca.pem");
const CERTIFICATE: &[u8] = include_bytes!("../../websocket/tests/support/certs/server.pem");
const KEY: &[u8] = include_bytes!("../../websocket/tests/support/certs/server.key");

// Answers one request on each connection.
async fn serve() -> String {
    let mut config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from_pem_slice(CERTIFICATE).unwrap()],
            PrivateKeyDer::from_pem_slice(KEY).unwrap(),
        )
        .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "https://localhost:{}",
        listener.local_addr().unwrap().port()
    );

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            if let Ok(mut stream) = acceptor.accept(stream).await {
                if stream.get_ref().1.alpn_protocol() == Some(b"h2") {
                    let mut connection = server::handshake(stream).await.unwrap();
                    let (_, mut response) = connection.accept().await.unwrap().unwrap();
                    response
                        .send_response(http::Response::new(()), true)
                        .unwrap();
                    connection.graceful_shutdown();
                    let _ = connection.accept().await;
                    continue;
                }

                let answer = b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";
                let _ = stream.read(&mut [0; 10_000]).await.unwrap();
                stream.write_all(answer).await.unwrap();
                stream.shutdown().await.unwrap();
            }
        }
    });

    url
}

fn client_config(trusts_server: bool) -> ClientConfig {
    let mut roots = RootCertStore::empty();
    if trusts_server {
        roots
            .add(CertificateDer::from_pem_slice(CA).unwrap())
            .unwrap();
    }

    ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

fn auth() -> Auth {
    Auth::bearer(SecretString::try_from("key".to_owned()).unwrap())
}

#[cfg(feature = "tls")]
#[tokio::test]
async fn negotiates_http2_only_when_enabled() {
    use kelson_http_client::reqwest::{Certificate, Version};

    let ca = Certificate::from_pem(CA).unwrap();
    let client = HttpClient::builder(serve().await, Auth::none())
        .configure(|http| http.no_proxy().tls_certs_only([ca]))
        .max_retries(0)
        .build()
        .unwrap();
    let response = client.get("/").send().await.unwrap();
    let expected = if cfg!(feature = "http2") {
        Version::HTTP_2
    } else {
        Version::HTTP_11
    };
    assert_eq!(response.version(), expected);
}

#[tokio::test]
async fn the_settings_of_the_application_decide_which_server_is_trusted() {
    let url = serve().await;
    for trusts_server in [true, false] {
        let config = client_config(trusts_server);
        let client = HttpClient::builder(&url, auth())
            .configure(|http| http.tls_backend_preconfigured(config))
            .max_retries(0)
            .build()
            .unwrap();
        let result = client.get("/").send().await;
        assert_eq!(result.is_ok(), trusts_server, "{result:?}");
    }
}

// Run with `--no-default-features --features rustls`.
#[cfg(not(feature = "tls"))]
#[tokio::test]
async fn a_client_without_a_crypto_provider_is_an_error_and_no_panic() {
    use kelson_http_client::{Error, OAuth2};

    let error = HttpClient::new("https://api.example.com", auth()).unwrap_err();
    assert!(matches!(error, Error::Setup(_)), "{error:?}");
    let oauth = OAuth2::new("https://auth.example.com", "app");
    let error = oauth
        .client_credentials()
        .build()
        .token()
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Token(_)), "{error:?}");
}
