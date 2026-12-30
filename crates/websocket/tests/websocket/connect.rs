//! Tests WebSocket addresses, TCP connection failures and the HTTP upgrade.

use std::{io::ErrorKind, time::Duration};

use kelson_websocket::{
    Origin, WebSocket, WebSocketError, connect, tungstenite::ClientRequestBuilder,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

use super::support::TIMEOUT;

#[tokio::test]
async fn connects_by_url_and_exchanges_messages() {
    timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());
        let allowed = ["https://app.example.org".parse().unwrap()];
        let accept = || accept(&listener, &allowed);

        // The server checks the Origin of a request that names one.
        let request = ClientRequestBuilder::new(url.parse().unwrap())
            .with_header("Origin", "https://other.example.org");
        let (denied, server) = tokio::join!(connect(request), accept());
        assert!(
            matches!(&denied, Err(error) if error.upgrade_status() == Some(403)),
            "{denied:?}"
        );
        assert!(server.is_err());

        // Spawning the call checks that its future can move between threads.
        let (client, server) = tokio::join!(tokio::spawn(connect(url)), accept());
        let mut client = client.unwrap().unwrap();
        let mut server = server.unwrap();
        client.send_text("hello").await.unwrap();
        let text = server.recv_text().await.unwrap().unwrap();
        server.send_text(text).await.unwrap();
        assert_eq!(client.recv_text().await.unwrap().as_deref(), Some("hello"));

        let (closed, end) = tokio::join!(server.close(), client.recv_text());
        closed.unwrap();
        assert_eq!(end.unwrap(), None);
        assert!(matches!(
            client.recv_text().await,
            Err(WebSocketError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn refuses_plaintext_to_another_machine() {
    timeout(TIMEOUT, async {
        // These addresses are reserved for documentation.
        for url in ["ws://192.0.2.1/", "ws://[2001:db8::1]:8080/rpc"] {
            let error = connect(url).await.unwrap_err();
            assert!(
                matches!(error, WebSocketError::PlaintextNotAllowed),
                "{url}: {error:?}"
            );
            // The message alone tells the developer what to change.
            let shown = error.to_string();
            assert!(shown.contains("allow_plaintext()"), "{url}: {shown}");
        }
    })
    .await
    .unwrap();
}

// Linux and macOS connect 0.0.0.0 to this machine, though it is not a loopback address.
#[cfg(unix)]
#[tokio::test]
async fn allow_plaintext_lifts_the_refusal() {
    timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://0.0.0.0:{}/", listener.local_addr().unwrap().port());

        let refused = connect(url.as_str()).await;
        assert!(
            matches!(refused, Err(WebSocketError::PlaintextNotAllowed)),
            "{refused:?}"
        );
        assert_no_connection(&listener).await;

        let allowed = kelson_websocket::Connector::default()
            .allow_plaintext()
            .connect(url);
        let (client, server) = tokio::join!(allowed, accept(&listener, &[]));
        client.unwrap();
        server.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn connects_to_loopback_by_name() {
    // The name can resolve to `::1` first, where nothing listens.
    timeout(Duration::from_secs(20), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        assert_connects(&listener, "localhost").await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn connects_to_an_ipv6_address() {
    timeout(TIMEOUT, async {
        // Some containers have no IPv6 loopback to listen on.
        let listener = match TcpListener::bind("[::1]:0").await {
            Err(error) if error.kind() == ErrorKind::AddrNotAvailable => return,
            bound => bound.unwrap(),
        };

        assert_connects(&listener, "[::1]").await;
    })
    .await
    .unwrap();
}

// Without the `tls` feature, the default connector has no TLS settings, with or without `rustls`.
#[cfg(not(feature = "tls"))]
#[tokio::test]
async fn refuses_wss_before_connecting_without_tls_settings() {
    timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());

        // No name under `.invalid` resolves, so a lookup would report another failure.
        for url in [url.as_str(), "wss://kelson.invalid/"] {
            let secure = connect(url).await;
            assert!(
                matches!(&secure, Err(WebSocketError::TlsNotConfigured)),
                "{url}: {secure:?}"
            );
            assert!(!secure.unwrap_err().is_transient(), "{url}");
        }
        assert_no_connection(&listener).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn refuses_a_scheme_it_cannot_speak_before_connecting() {
    timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();

        for url in [
            format!("http://{address}/"),
            address.to_string(),
            "ws://[broken".to_owned(),
        ] {
            let result = connect(url.as_str()).await;
            assert!(
                matches!(&result, Err(WebSocketError::InvalidUrl)),
                "{url}: {result:?}"
            );
        }

        assert_no_connection(&listener).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn refuses_an_invalid_port_instead_of_using_port_80() {
    timeout(TIMEOUT, async {
        for url in [
            "ws://127.0.0.1:99999/",
            "ws://127.0.0.1:65536/",
            "ws://127.0.0.1:http/",
            "ws://127.0.0.1:/",
            "ws://user@[::1]:99999/",
        ] {
            let result = connect(url).await;
            assert!(
                matches!(&result, Err(error) if is_local_refusal(error, ErrorKind::InvalidInput)),
                "{url}: {result:?}"
            );
            assert!(!result.unwrap_err().is_transient(), "{url}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn sends_no_credentials_from_the_url() {
    timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://user:secret@{}/", listener.local_addr().unwrap());
        let head = "401 Unauthorized\r\n";
        let (result, (sent, _stream)) = tokio::join!(connect(url), refuse(&listener, head));

        assert_eq!(result.unwrap_err().upgrade_status(), Some(401));
        assert!(
            !sent.to_ascii_lowercase().contains("authorization:"),
            "{sent}"
        );
        assert!(!sent.contains("secret"), "{sent}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn sends_the_request_and_reports_how_the_server_refused_it() {
    timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();

        for (head, status, transient, retry_after) in [
            ("408 Request Timeout\r\n", 408, true, None),
            ("425 Too Early\r\n", 425, true, None),
            (
                "429 Too Many Requests\r\nRetry-After: +7\r\n",
                429,
                true,
                None,
            ),
            (
                "503 Service Unavailable\r\nRetry-After: 1\r\nRetry-After: 1\r\n",
                503,
                true,
                None,
            ),
            ("401 Unauthorized\r\n", 401, false, None),
            ("401 Unauthorized\r\nRetry-After: 5\r\n", 401, false, None),
            (
                "429 Too Many Requests\r\nRetry-After: 7\r\n",
                429,
                true,
                Some(7),
            ),
            (
                "503 Service Unavailable\r\nRetry-After: 2\r\n",
                503,
                true,
                Some(2),
            ),
            // Only the delay in seconds is read, not a date.
            (
                "503 Service Unavailable\r\nRetry-After: Wed, 21 Oct 2026 07:28:00 GMT\r\n",
                503,
                true,
                None,
            ),
            // A server error may pass, though a service reports it as its own fault.
            (
                "500 Internal Server Error\r\nRetry-After: 9\r\n",
                500,
                true,
                None,
            ),
            ("302 Found\r\nLocation: /elsewhere\r\n", 302, false, None),
        ] {
            let url = format!("ws://{address}/rpc?tenant=a");
            let request = ClientRequestBuilder::new(url.parse().unwrap())
                .with_header("Authorization", "Bearer token");
            let (result, (sent, _stream)) = tokio::join!(connect(request), refuse(&listener, head));

            assert!(sent.starts_with("GET /rpc?tenant=a HTTP/1.1\r\n"), "{sent}");
            // Header names are not case-sensitive.
            let headers = sent.to_ascii_lowercase();
            assert!(
                headers.contains(&format!("\r\nhost: {address}\r\n")),
                "{sent}"
            );
            assert!(
                sent.lines()
                    .filter_map(|line| line.split_once(": "))
                    .any(|(name, value)| name.eq_ignore_ascii_case("authorization")
                        && value == "Bearer token"),
                "{sent}"
            );
            assert!(!headers.contains("origin:"), "{sent}");

            let error = result.unwrap_err();
            assert_eq!(error.upgrade_status(), Some(status), "{head}");

            assert_eq!(error.is_transient(), transient, "{head}");
            assert_eq!(
                error.retry_after(),
                retry_after.map(Duration::from_secs),
                "{head}"
            );
        }

        assert_eq!(WebSocketError::Closed.upgrade_status(), None);
    })
    .await
    .unwrap();
}

// Reads one upgrade request, answers with the status line and headers in `head`, and returns the
// request with the stream that must stay open.
async fn refuse(listener: &TcpListener, head: &str) -> (String, TcpStream) {
    let (mut stream, _) = listener.accept().await.unwrap();
    let request = read_request(&mut stream).await;
    let response = format!("HTTP/1.1 {head}Content-Length: 0\r\n\r\n");
    stream.write_all(response.as_bytes()).await.unwrap();

    (String::from_utf8(request).unwrap(), stream)
}

// Connects to `listener` with a URL that names it as `host`.
async fn assert_connects(listener: &TcpListener, host: &str) {
    let url = format!("ws://{host}:{}/", listener.local_addr().unwrap().port());
    let (client, server) = tokio::join!(connect(url), accept(listener, &[]));
    assert!(client.is_ok(), "{host}: {client:?}");
    assert!(server.is_ok(), "{host}: {server:?}");
}

// A connection that the client had opened would already wait in the listener's queue.
async fn assert_no_connection(listener: &TcpListener) {
    let accepted = timeout(Duration::from_millis(100), listener.accept()).await;
    assert!(accepted.is_err(), "{accepted:?}");
}

async fn accept(
    listener: &TcpListener,
    allowed_origins: &[Origin],
) -> Result<WebSocket<TcpStream>, WebSocketError> {
    let (stream, _) = listener.accept().await.unwrap();

    WebSocket::accept(stream, allowed_origins).await
}

async fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(stream.read_u8().await.unwrap());
    }

    request
}

// Returns whether the client itself refused to connect, with an I/O error of `kind`.
fn is_local_refusal(error: &WebSocketError, kind: ErrorKind) -> bool {
    matches!(
        error,
        WebSocketError::Connect(error) if error.kind() == kind && error.raw_os_error().is_none()
    )
}
