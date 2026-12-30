//! HTTP/1.1 upgrade requests on an axum route.

#![cfg(test)]

use std::{
    future::{Ready, ready},
    thread::panicking,
    time::Duration,
};

use hyper::server::conn::http1;
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use kelson_websocket::{
    MAX_MESSAGE_SIZE, WebSocketError, WebSocketUpgrade,
    axum::{
        Router,
        extract::FromRequestParts,
        http::{HeaderMap, StatusCode, Version, header},
        routing::any,
    },
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex},
    sync::mpsc,
    time::timeout,
};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE: &str = concat!(
    "GET /rpc HTTP/1.1\r\n",
    "Host: localhost\r\n",
    "Connection: keep-alive, Upgrade\r\n",
    "Upgrade: websocket\r\n",
    "Sec-WebSocket-Version: 13\r\n",
    "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
);

#[tokio::test]
async fn accepts_connection_tokens_across_lines_and_keeps_the_first_frame() {
    timeout(TIMEOUT, async {
        for connection in [
            "keep-alive, Upgrade",
            "keep-alive\r\nConnection: h2c,\tuPgRaDe",
        ] {
            let (tx, mut rx) = mpsc::channel(1);
            let route = any(
                move |upgrade: WebSocketUpgrade, headers: HeaderMap| async move {
                    let lines = headers.get_all(header::CONNECTION).iter().count();
                    upgrade.on_upgrade(move |mut socket| async move {
                        let limit = socket.message_limit();
                        let first = socket.recv_text().await.unwrap();
                        tx.send((lines, limit, first)).await.unwrap();
                    })
                },
            );
            let mut request = HANDSHAKE
                .replace("keep-alive, Upgrade", connection)
                .into_bytes();
            // A masked text frame with a zero mask, sent before the 101 to exercise read-ahead.
            let text = b"first";
            request.extend([0x81, 0x80 | text.len() as u8, 0, 0, 0, 0]);
            request.extend(text);

            let app = Router::new().route("/rpc", route);
            assert_eq!(status(app, &request).await, 101);
            let (lines, limit, first) = rx.recv().await.unwrap();
            assert_eq!(lines, connection.lines().count());
            assert_eq!(limit, MAX_MESSAGE_SIZE);
            assert_eq!(first, Some("first".to_owned()));
        }
    })
    .await
    .unwrap();
}

// A limit below 125 bytes must still let control frames through, and a longer frame must fail
// from its header alone.
#[tokio::test]
async fn a_small_limit_keeps_room_for_control_frames() {
    timeout(TIMEOUT, async {
        let (tx, mut rx) = mpsc::channel(2);
        let route = any(move |upgrade: WebSocketUpgrade| async move {
            let limit = 64;
            upgrade
                .max_message_size(limit)
                .on_upgrade(move |mut socket| async move {
                    assert_eq!(socket.message_limit(), limit);
                    for _ in 0..2 {
                        tx.send(socket.recv_text().await).await.unwrap();
                    }
                })
        });
        let text = b"first";
        let mut request = HANDSHAKE.as_bytes().to_vec();
        // Each frame has a zero mask: a ping of 125 bytes, the text, and a text header that
        // announces 126 bytes.
        request.extend([0x89, 0x80 | 125, 0, 0, 0, 0]);
        request.extend([b'p'; 125]);
        request.extend([0x81, 0x80 | text.len() as u8, 0, 0, 0, 0]);
        request.extend(text);
        request.extend([0x81, 0x80 | 126, 0, 126, 0, 0, 0, 0]);

        let app = Router::new().route("/rpc", route);
        // Keep the client open so the server can answer the ping.
        let (code, _client) = respond(app, &request).await;
        assert_eq!(code, 101);
        let first = rx.recv().await.unwrap();
        assert!(
            matches!(&first, Ok(Some(text)) if text == "first"),
            "{first:?}"
        );
        let second = rx.recv().await.unwrap();
        assert!(
            matches!(&second, Err(WebSocketError::MessageTooLarge)),
            "{second:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rejects_queries_wrong_methods_and_malformed_handshakes() {
    timeout(TIMEOUT, async {
        let route = any(|_: WebSocketUpgrade| async { StatusCode::OK });
        let app = Router::new().route("/rpc", route);
        for (from, to, expected) in [
            ("/rpc ", "/rpc?token=x ", 403),
            ("/rpc ", "/rpc? ", 403),
            ("GET ", "POST ", 405),
            ("HTTP/1.1", "HTTP/1.0", 400),
            // The query is checked first, then the version, then the method.
            ("GET /rpc HTTP/1.1", "POST /rpc? HTTP/1.0", 403),
            ("GET /rpc HTTP/1.1", "POST /rpc HTTP/1.0", 400),
            ("keep-alive, Upgrade", "keep-alive, xupgrade", 400),
            ("Upgrade: websocket", "Upgrade: example", 400),
            ("Version: 13", "Version: 12", 400),
            ("dGhlIHNhbXBsZSBub25jZQ==", "bad", 400),
        ] {
            let request = HANDSHAKE.replace(from, to);
            assert_eq!(
                status(app.clone(), request.as_bytes()).await,
                expected,
                "{to}"
            );
        }

        for field in [
            "Upgrade: websocket",
            "Sec-WebSocket-Version: 13",
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==",
        ] {
            let missing = HANDSHAKE.replace(&format!("{field}\r\n"), "");
            assert_eq!(
                status(app.clone(), missing.as_bytes()).await,
                400,
                "{field}"
            );
            let duplicate = HANDSHAKE.replace(field, &format!("{field}\r\n{field}"));
            assert_eq!(
                status(app.clone(), duplicate.as_bytes()).await,
                400,
                "{field}"
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn requires_http_11_and_an_upgradable_connection() {
    let request = "ws://localhost/rpc".into_client_request().unwrap();
    let (mut parts, ()) = request.into_parts();
    for (version, expected) in [
        (Version::HTTP_2, StatusCode::BAD_REQUEST),
        (Version::HTTP_11, StatusCode::UPGRADE_REQUIRED),
    ] {
        parts.version = version;
        let rejection = WebSocketUpgrade::from_request_parts(&mut parts, &())
            .await
            .unwrap_err();
        assert_eq!(rejection, expected);
    }
}

#[tokio::test]
async fn a_failed_upgrade_drops_the_callback_without_calling_it() {
    timeout(TIMEOUT, async {
        let (tx, mut rx) = mpsc::channel(2);
        let route = any(move |upgrade: WebSocketUpgrade| async move {
            let calls = tx.clone();
            let dropped = ReportDrop(tx);
            let response = upgrade.on_upgrade(move |_| record_call(&calls, &dropped));
            assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
            // Replacing the response prevents hyper from handing over the connection.
            StatusCode::CONFLICT
        });
        let app = Router::new().route("/rpc", route);
        assert_eq!(status(app, HANDSHAKE.as_bytes()).await, 409);
        // The task ends on its own rather than by a panic.
        assert_eq!(rx.recv().await, Some("dropped"));
        assert_eq!(rx.recv().await, None);
    })
    .await
    .unwrap();
}

fn record_call(calls: &mpsc::Sender<&'static str>, _: &ReportDrop) -> Ready<()> {
    calls.try_send("called").unwrap();

    ready(())
}

// Reports when a callback that owns it is dropped, and whether a panic did it.
struct ReportDrop(mpsc::Sender<&'static str>);

impl Drop for ReportDrop {
    fn drop(&mut self) {
        let event = if panicking() { "panicked" } else { "dropped" };
        let _ = self.0.try_send(event);
    }
}

async fn status(app: Router, request: &[u8]) -> u16 {
    respond(app, request).await.0
}

// Buffer the entire request before hyper reads it so the first frame arrives with the headers.
async fn respond(app: Router, request: &[u8]) -> (u16, BufReader<DuplexStream>) {
    let (mut client, server) = duplex(4096);
    client.write_all(request).await.unwrap();
    http1::Builder::new()
        .keep_alive(false)
        .serve_connection(TokioIo::new(server), TowerToHyperService::new(app))
        .with_upgrades()
        .await
        .unwrap();

    let mut line = String::new();
    let mut client = BufReader::new(client);
    client.read_line(&mut line).await.unwrap();
    let code = line.split_whitespace().nth(1).unwrap().parse().unwrap();

    (code, client)
}
