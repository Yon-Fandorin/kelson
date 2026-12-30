//! Checks server names, protocol versions, the HTTP upgrade and message I/O over TLS.

use std::{
    error::Error as _,
    io::{self, Write as _},
    sync::Arc,
};

use rustls::{ServerConfig, version::TLS12};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

use super::{
    support::trusting_test_ca,
    tls_support::{SERVER, TEST_LIMIT, accept_tls, answer, server_config, server_config_of},
};
use crate::{
    WebSocket, WebSocketError,
    tungstenite::{ClientRequestBuilder, http::Uri},
};

#[tokio::test]
async fn connects_by_name_or_ip_address() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        // The handshake carries the server name only when the URL has a name.
        for (host, named) in [("localhost", Some("localhost")), ("127.0.0.1", None)] {
            let url = format!("wss://{host}:{port}/rpc");
            assert_carries_text(&listener, &url, server_config(SERVER), named).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn connects_to_an_ipv6_address() {
    timeout(TEST_LIMIT, async {
        // Some containers have no IPv6 loopback to listen on.
        let listener = match TcpListener::bind("[::1]:0").await {
            Err(error) if error.kind() == io::ErrorKind::AddrNotAvailable => return,
            bound => bound.unwrap(),
        };

        let url = format!("wss://{}/rpc", listener.local_addr().unwrap());

        assert_carries_text(&listener, &url, server_config(SERVER), None).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn speaks_tls_1_2_with_a_server_that_has_no_newer_version() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());
        let server = server_config_of(&TLS12, SERVER);

        assert_carries_text(&listener, &url, server, None).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn reports_how_a_server_refused_the_upgrade() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url: Uri = format!("wss://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let request =
            ClientRequestBuilder::new(url).with_header("Authorization", "Bearer secret-token");
        let refuse = async {
            let mut stream = accept_tls(&listener, server_config(SERVER)).await.unwrap();
            let mut sent = Vec::new();
            while !sent.ends_with(b"\r\n\r\n") {
                sent.push(stream.read_u8().await.unwrap());
            }

            stream
                .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            stream.flush().await.unwrap();

            (String::from_utf8(sent).unwrap(), stream)
        };

        let (result, (sent, _stream)) = tokio::join!(trusting_test_ca().connect(request), refuse);

        // The token went out inside TLS and stays out of the error.
        assert!(sent.contains("secret-token"), "{sent}");
        let error = result.unwrap_err();
        assert_eq!(error.upgrade_status(), Some(401), "{error:?}");
        let shown = format!("{error}\n{error:?}");
        assert!(!shown.contains("secret-token"), "{shown}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_broken_record_after_connecting_is_a_lost_connection() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());
        let serve = async {
            let (stream, _) = listener.accept().await.unwrap();
            // A second handle writes to the connection past TLS.
            let stream = stream.into_std().unwrap();
            let raw = stream.try_clone().unwrap();
            let stream = TcpStream::from_std(stream).unwrap();
            let tls = TlsAcceptor::from(server_config(SERVER))
                .accept(stream)
                .await
                .unwrap();

            (WebSocket::accept(tls, &[]).await.unwrap(), raw)
        };

        let (client, (_socket, mut raw)) = tokio::join!(trusting_test_ca().connect(url), serve);
        let mut client = client.unwrap();

        // The peer cannot decrypt this application data record with the negotiated key.
        let mut record = vec![0x17, 0x03, 0x03, 0x00, 0x20];
        record.resize(record.len() + 0x20, 0);
        raw.write_all(&record).unwrap();

        let error = client.recv_text().await.unwrap_err();
        assert!(matches!(error, WebSocketError::Io(_)), "{error:?}");
        assert!(error.is_transient(), "{error:?}");
        assert!(
            error.source().unwrap().to_string().contains("decrypt"),
            "{error:?}"
        );
    })
    .await
    .unwrap();
}

// Connects to `url`, served with `config`, and exchanges one message. `named` is the server name
// that the client must send in the handshake.
async fn assert_carries_text(
    listener: &TcpListener,
    url: &str,
    config: Arc<ServerConfig>,
    named: Option<&str>,
) {
    let serve = async {
        let tls = accept_tls(listener, config).await.unwrap();
        assert_eq!(tls.get_ref().1.server_name(), named, "{url}");
        let mut socket = WebSocket::accept(tls, &[]).await.unwrap();
        answer(&mut socket).await;

        socket
    };

    let call = async {
        let mut client = trusting_test_ca().connect(url).await.unwrap();
        client.send_text("ping").await.unwrap();
        let reply = client.recv_text().await.unwrap().unwrap();
        assert_eq!(reply, "ping", "{url}");

        client
    };

    tokio::join!(serve, call);
}
