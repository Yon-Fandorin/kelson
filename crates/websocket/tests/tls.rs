//! Tests the TLS connector, with the settings of the operating system or of the application, and
//! WebSockets over streams secured by the application.

#![cfg(test)]

#[path = "support/slow_link.rs"]
mod slow_link;
#[path = "support/tls.rs"]
mod tls_support;

#[cfg(all(unix, feature = "tls"))]
use std::error::Error as _;
use std::{sync::Arc, time::Duration};

use kelson_websocket::{
    Connector, WebSocket, WebSocketError,
    rustls::{self, ClientConfig, RootCertStore, pki_types::ServerName, version::TLS13},
};
#[cfg(feature = "tls")]
use kelson_websocket::{
    connect,
    tungstenite::{ClientRequestBuilder, http::Uri},
};
use tokio::{
    io::DuplexStream,
    net::{TcpListener, TcpStream},
    time::{Instant, timeout},
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector, client::TlsStream as ClientTlsStream, server::TlsStream,
};

use self::{
    slow_link::slow_link,
    tls_support::{
        Identity, OTHER_NAME, SERVER, TEST_LIMIT, accept_tls, answer, certificate, key,
        lasting_tls_failure, mutual_server_config, provider, server_config, test_ca_config,
        test_roots,
    },
};

const CLIENT: Identity = Identity {
    certificate: include_str!("support/certs/client.pem"),
    key: include_str!("support/certs/client.key"),
};

#[test]
fn debug_output_of_the_connector_leaves_out_its_tls_configuration() {
    let with_settings = Connector::default().tls_config(Arc::new(client_certificate_config()));

    for connector in [Connector::default(), with_settings] {
        let shown = format!("{connector:?}");

        // The address of a function would change from run to run.
        assert!(!shown.contains("0x"), "{shown}");
        assert!(!shown.contains("ClientConfig"), "{shown}");
        assert!(shown.contains("allow_plaintext: false"), "{shown}");
    }
}

// The operating system does not trust the test CA, so with `tls` this also shows that the
// configuration of the application replaces the checks of the operating system.
#[tokio::test]
async fn a_configuration_from_the_app_secures_a_wss_url() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connector = Connector::default().tls_config(Arc::new(test_ca_config().unwrap()));

        for host in ["localhost", "127.0.0.1"] {
            let connect = connector.clone().connect(format!("wss://{host}:{port}/"));
            let serve = async {
                let tls = accept_tls(&listener, server_config(SERVER)).await.unwrap();

                WebSocket::accept(tls, &[]).await.unwrap()
            };

            let (client, mut socket) = tokio::join!(connect, serve);
            let mut client = client.unwrap();

            client.send_text("ping").await.unwrap();
            answer(&mut socket).await;
            assert_eq!(client.recv_text().await.unwrap().as_deref(), Some("ping"));
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_client_certificate_from_the_app_reaches_a_server_that_requires_one() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://localhost:{}/", listener.local_addr().unwrap().port());
        let connector = Connector::default().tls_config(Arc::new(client_certificate_config()));
        let serve = async {
            let tls = accept_tls(&listener, mutual_server_config(&TLS13))
                .await
                .unwrap();
            assert_eq!(
                tls.get_ref().1.peer_certificates(),
                Some(&[certificate(CLIENT)][..])
            );

            WebSocket::accept(tls, &[]).await.unwrap()
        };

        let (client, _socket) = tokio::join!(connector.connect(url), serve);

        client.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn refuses_a_server_that_the_configuration_from_the_app_does_not_trust() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://localhost:{}/", listener.local_addr().unwrap().port());
        let without_the_ca = ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(RootCertStore::empty())
            .with_no_client_auth();
        // The second server shows a certificate of the trusted CA for another name than the host.
        let cases = [
            (without_the_ca, SERVER),
            (test_ca_config().unwrap(), OTHER_NAME),
        ];

        for (config, identity) in cases {
            let connector = Connector::default().tls_config(Arc::new(config));
            let (result, _) = tokio::join!(
                connector.connect(url.as_str()),
                accept_tls(&listener, server_config(identity))
            );

            let error = result.unwrap_err();
            let failure = lasting_tls_failure(&error);
            assert!(
                matches!(failure, rustls::Error::InvalidCertificate(_)),
                "{error:?}"
            );
        }
    })
    .await
    .unwrap();
}

// Linux and macOS resolve `127.1`, which rustls takes neither as an address nor as a name.
#[cfg(all(unix, feature = "tls"))]
#[tokio::test]
async fn a_host_that_cannot_be_a_server_name_is_a_lasting_failure() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://127.1:{}/", listener.local_addr().unwrap().port());

        let error = connect(url).await.unwrap_err();

        assert!(matches!(error, WebSocketError::Connect(_)), "{error:?}");
        assert!(!error.is_transient(), "{error:?}");
        let detail = error.source().unwrap().to_string();
        assert!(detail.contains("invalid dns name"), "{error:?}");
        assert!(!error.to_string().contains(&detail), "{error:?}");
    })
    .await
    .unwrap();
}

// Needs the CA certificates of the operating system: without any, the configuration fails before
// the client sees the certificate of the server.
#[cfg(feature = "tls")]
#[tokio::test]
async fn refuses_a_certificate_that_the_operating_system_does_not_trust() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut hosts = vec!["localhost", "127.0.0.1"];
        // Linux and macOS connect 0.0.0.0 to this machine, though it is not a loopback address,
        // so this host also shows that `wss://` needs no permission to reach another machine.
        if cfg!(unix) {
            hosts.push("0.0.0.0");
        }

        for host in hosts {
            let url: Uri = format!("wss://{host}:{port}/").parse().unwrap();
            let request =
                ClientRequestBuilder::new(url).with_header("Authorization", "Bearer secret-token");
            // The public connector uses the operating system verifier.
            let (result, _) = tokio::join!(
                connect(request),
                accept_tls(&listener, server_config(SERVER))
            );

            let error = result.unwrap_err();
            let failure = lasting_tls_failure(&error);
            assert!(
                matches!(failure, rustls::Error::InvalidCertificate(_)),
                "{host}: {error:?}"
            );
            let shown = format!("{error}\n{error:?}");
            assert!(!shown.contains("secret-token"), "{shown}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_stream_that_the_app_secured_with_its_own_certificate_carries_text() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let connect = async {
            let stream = TcpStream::connect(address).await.unwrap();
            let name = ServerName::try_from("localhost").unwrap();
            let tls = TlsConnector::from(Arc::new(client_certificate_config()))
                .connect(name, stream)
                .await
                .unwrap();
            Connector::default()
                .connect_stream(tls, "wss://localhost/rpc")
                .await
                .unwrap()
        };

        let serve = async {
            let tls = accept_tls(&listener, mutual_server_config(&TLS13))
                .await
                .unwrap();
            assert_eq!(
                tls.get_ref().1.peer_certificates(),
                Some(&[certificate(CLIENT)][..])
            );

            WebSocket::accept(tls, &[]).await.unwrap()
        };

        let (mut client, mut socket) = tokio::join!(connect, serve);

        client.send_text("ping").await.unwrap();
        answer(&mut socket).await;
        assert_eq!(client.recv_text().await.unwrap().as_deref(), Some("ping"));
    })
    .await
    .unwrap();
}

// TLS hides from the WebSocket how the bytes that it holds leave, so the virtual clock and a slow
// link show that the keep-alive still sees a large message move.
#[tokio::test(start_paused = true)]
async fn a_large_message_over_a_slow_tls_connection_is_not_cut_off() {
    const LIMIT: Duration = Duration::from_secs(30);

    let (near, far) = slow_link(None);
    let (client, server) = tls_pair(near, far).await;
    let mut client = client.keep_alive_timeout(LIMIT);
    let mut server = server.keep_alive_timeout(LIMIT);
    // At 1 kB per second the message takes two minutes each way.
    let large = "x".repeat(120_000);
    let echo = async {
        let text = server.recv_text().await.unwrap().unwrap();
        server.send_text(text).await.unwrap();

        server
    };

    let started = Instant::now();
    let call = async {
        client.send_text(&large).await.unwrap();
        assert_eq!(client.recv_text().await.unwrap().unwrap(), large);
    };

    let both = async { tokio::join!(call, echo) };
    // An hour of virtual time bounds the wait, if the keep-alive is broken.
    let ((), _server) = timeout(Duration::from_secs(3600), both).await.unwrap();

    assert!(started.elapsed() > LIMIT * 7, "{:?}", started.elapsed());
}

// Returns a configuration that trusts the test CA and shows the client certificate.
fn client_certificate_config() -> ClientConfig {
    ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(test_roots())
        .with_client_auth_cert(vec![certificate(CLIENT)], key(CLIENT))
        .unwrap()
}

// Upgrades a TLS client and server that talk over the two streams.
async fn tls_pair(
    near: DuplexStream,
    far: DuplexStream,
) -> (
    WebSocket<ClientTlsStream<DuplexStream>>,
    WebSocket<TlsStream<DuplexStream>>,
) {
    let name = ServerName::try_from("localhost").unwrap();
    let connector = TlsConnector::from(Arc::new(test_ca_config().unwrap()));
    let connect = async {
        let tls = connector.connect(name, near).await.unwrap();

        Connector::default()
            .connect_stream(tls, "wss://localhost/")
            .await
            .unwrap()
    };

    let accept = async {
        let tls = TlsAcceptor::from(server_config(SERVER))
            .accept(far)
            .await
            .unwrap();

        WebSocket::accept(tls, &[]).await.unwrap()
    };

    tokio::join!(connect, accept)
}
