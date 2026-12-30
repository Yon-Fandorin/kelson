use std::{
    error::Error as _,
    io::{self, Cursor},
};

use kelson_websocket::{
    Origin, WebSocket, WebSocketError,
    tungstenite::{
        ClientRequestBuilder, Error,
        client::IntoClientRequest,
        http::{HeaderValue, StatusCode, Uri, header::ORIGIN},
    },
};
use tokio::{
    io::{AsyncWriteExt, duplex},
    time::timeout,
};
use tokio_tungstenite::client_async;

use super::support::{ALLOWED, ORIGIN_URL, PIPE_BYTES, TIMEOUT, URL};

#[tokio::test]
async fn upgrade_refuses_other_web_pages_and_any_query() {
    const OTHER_URL: &str = "https://other.example.org";

    for (url, origins, listed) in [
        (URL, vec!["null"], vec![ORIGIN_URL]),
        (URL, vec![""], vec![ORIGIN_URL]),
        (URL, vec![ORIGIN_URL], vec![]),
        (URL, vec![OTHER_URL], vec![ORIGIN_URL]),
        (URL, vec!["https://app.example.org.other"], vec![ORIGIN_URL]),
        (URL, vec![ORIGIN_URL, ORIGIN_URL], vec![ORIGIN_URL]),
        (URL, vec![ORIGIN_URL, OTHER_URL], vec![ORIGIN_URL]),
        // A value outside ASCII is still an Origin.
        (URL, vec!["\u{ff}"], vec![ORIGIN_URL]),
        (
            "ws://localhost/rpc?token=x",
            vec![ORIGIN_URL],
            vec![ORIGIN_URL],
        ),
        ("ws://localhost/rpc?token=x", vec![], vec![ORIGIN_URL]),
    ] {
        let (server, client) = duplex(PIPE_BYTES);
        let mut request = url.into_client_request().unwrap();
        for &value in &origins {
            request
                .headers_mut()
                .append(ORIGIN, HeaderValue::from_bytes(value.as_bytes()).unwrap());
        }

        let case = format!("{url} {origins:?}, allowed {listed:?}");
        let listed: Vec<Origin> = listed.iter().map(|text| text.parse().unwrap()).collect();

        let (accepted, connected) = timeout(TIMEOUT, async {
            tokio::join!(
                WebSocket::accept(server, &listed),
                client_async(request, client)
            )
        })
        .await
        .unwrap();
        assert!(
            matches!(&accepted, Err(error) if is_forbidden(error)),
            "{case}: {accepted:?}"
        );
        assert!(
            matches!(
                &connected,
                Err(Error::Http(response)) if response.status() == StatusCode::FORBIDDEN
            ),
            "{case}: {connected:?}"
        );
    }
}

#[tokio::test]
async fn upgrade_accepts_a_client_that_sends_no_origin() {
    for listed in [&ALLOWED[..], &[]] {
        let (server, client) = duplex(PIPE_BYTES);
        let request = URL.into_client_request().unwrap();

        let (accepted, connected) = timeout(TIMEOUT, async {
            tokio::join!(
                WebSocket::accept(server, listed),
                client_async(request, client)
            )
        })
        .await
        .unwrap();
        assert!(accepted.is_ok(), "{listed:?}: {accepted:?}");
        assert!(connected.is_ok(), "{listed:?}: {connected:?}");
    }
}

// Returns whether `error` reports an upgrade refused with HTTP 403.
fn is_forbidden(error: &WebSocketError) -> bool {
    error.upgrade_status() == Some(403)
}

#[tokio::test]
async fn connect_reports_a_refused_upgrade_or_an_invalid_request() {
    timeout(TIMEOUT, async {
        let (server, client) = duplex(PIPE_BYTES);
        let mut other = URL.into_client_request().unwrap();
        other.headers_mut().insert(
            ORIGIN,
            HeaderValue::from_static("https://other.example.org"),
        );
        let (accepted, connected) = tokio::join!(
            WebSocket::accept(server, &ALLOWED),
            kelson_websocket::Connector::default().connect_stream(client, other),
        );
        assert!(
            matches!(&accepted, Err(error) if is_forbidden(error)),
            "{accepted:?}"
        );
        assert!(
            matches!(&connected, Err(error) if is_forbidden(error)),
            "{connected:?}"
        );

        // A header value cannot hold a line break.
        let (_server, client) = duplex(PIPE_BYTES);
        let request = ClientRequestBuilder::new(Uri::from_static(URL))
            .with_header("Origin", "https://app.example.org\n");
        let broken = kelson_websocket::Connector::default()
            .connect_stream(client, request)
            .await;
        assert!(
            matches!(&broken, Err(WebSocketError::Handshake)),
            "{broken:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_refused_upgrade_keeps_the_response_out_of_debug_output() {
    let (mut server, client) = duplex(PIPE_BYTES);
    let response = b"HTTP/1.1 403 Forbidden\r\nSet-Cookie: private\r\nContent-Length: 3\r\n\r\nABC";
    server.write_all(response).await.unwrap();
    let error = kelson_websocket::Connector::default()
        .connect_stream(client, URL)
        .await
        .unwrap_err();
    assert_eq!(error.upgrade_status(), Some(403));
    assert!(error.source().is_none());
    for text in [
        format!("{error:?}"),
        format!("{error:#?}"),
        format!("{error}"),
    ] {
        assert!(!text.contains("private") && !text.contains("ABC"), "{text}");
    }
}

#[tokio::test]
async fn a_full_handshake_writer_returns_write_zero() {
    let mut request = concat!(
        "GET / HTTP/1.1\r\n",
        "Host: localhost\r\n",
        "Connection: Upgrade\r\n",
        "Upgrade: websocket\r\n",
        "Sec-WebSocket-Version: 13\r\n",
        "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
        "Origin: https://app.example.org\r\n\r\n",
    )
    .as_bytes()
    .to_vec();
    // Reading the request leaves the cursor at the end of the slice, so writing the response
    // makes no progress.
    let stream = Cursor::new(request.as_mut_slice());
    let failed = WebSocket::accept(stream, &ALLOWED).await.unwrap_err();

    assert!(
        matches!(
            &failed,
            WebSocketError::Io(error) if error.kind() == io::ErrorKind::WriteZero
        ),
        "{failed:?}"
    );
}
