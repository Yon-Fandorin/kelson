use std::{net::SocketAddr, num::NonZeroUsize, time::Duration};

use axum::{Router, http::StatusCode, response::IntoResponse, routing::get};
use futures_util::{SinkExt, StreamExt};
use kelson_http::{
    Http,
    kelson_websocket::{MAX_MESSAGE_SIZE, WebSocketError},
    lifecycle::Lifecycle,
    websocket::Upgrade,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time,
};
use tokio_tungstenite::{client_async, tungstenite};

use super::support::{connect, echo, exchange, routes, serve, within};

#[tokio::test]
async fn one_listener_serves_http_and_keeps_websockets_open_past_the_header_timeout() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let http = Http::new(routes()).max_connections(NonZeroUsize::MIN);
    tokio::spawn(http.serve_with_listener(listener, lifecycle.handle()));

    let mut client = connect(address, "/rpc").await;
    time::pause();
    time::sleep(Duration::from_secs(31)).await;
    time::resume();

    assert_eq!(exchange(&mut client, "first").await, "first");
    // The upgrade freed the only HTTP slot while the socket stayed open.
    assert!(get_raw(address, "/").await.starts_with("HTTP/1.1 200"));
    client
        .send(tungstenite::Message::Ping("p".into()))
        .await
        .unwrap();
    assert_eq!(exchange(&mut client, "second").await, "second");
}

#[tokio::test]
async fn a_shared_limit_can_reserve_a_slot_for_the_lifetime_of_a_websocket() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let sockets = lifecycle.handle().limited(NonZeroUsize::MIN);
    let route = get(move |upgrade: Upgrade| async move {
        let Ok(permit) = sockets.try_admit() else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };

        upgrade.on_upgrade(move |socket, handle| async move {
            echo(socket, handle).await;
            drop(permit);
        })
    });

    let address = serve(Router::new().route("/rpc", route), lifecycle.handle()).await;
    let mut first = connect(address, "/rpc").await;
    let stream = TcpStream::connect(address).await.unwrap();
    let next = client_async(format!("ws://{address}/rpc"), stream);
    let Err(tungstenite::Error::Http(response)) = within("the second handshake", next).await else {
        panic!("expected the server to refuse the second upgrade");
    };

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(exchange(&mut first, "still open").await, "still open");
}

#[tokio::test]
async fn a_message_over_the_limit_fails_the_receive() {
    // Exercise the default, a limit below a control frame and one above 16 MiB.
    for limit in [None, Some(64), Some(MAX_MESSAGE_SIZE * 5)] {
        let mut lifecycle = Lifecycle::new();
        lifecycle.mark_ready();
        let (seen, mut seen_rx) = mpsc::channel(2);
        let route = get(move |upgrade: Upgrade| async move {
            let upgrade = match limit {
                Some(limit) => upgrade.max_message_size(limit),
                None => upgrade,
            };

            upgrade.on_upgrade(move |mut socket, _| async move {
                for _ in 0..2 {
                    seen.send(socket.recv_text().await).await.unwrap();
                }
            })
        });

        let address = serve(Router::new().route("/rpc", route), lifecycle.handle()).await;
        let mut client = connect(address, "/rpc").await;

        // A small limit still lets full-size control frames through.
        let payload = vec![b'p'; 125];
        client
            .send(tungstenite::Message::Ping(payload.clone().into()))
            .await
            .unwrap();
        let pong = within("the pong", client.next()).await.unwrap().unwrap();
        assert_eq!(pong, tungstenite::Message::Pong(payload.into()));

        let mut text = "a".repeat(limit.unwrap_or(MAX_MESSAGE_SIZE));
        let largest = tungstenite::Message::text(text.clone());
        within("the send", client.send(largest)).await.unwrap();
        let first = within("the largest message", seen_rx.recv()).await.unwrap();
        assert_eq!(first.unwrap().as_deref(), Some(text.as_str()));

        text.push(' ');
        let too_large = tungstenite::Message::text(text);
        let _ = within("the send", client.send(too_large)).await;
        let second = within("the oversized message", seen_rx.recv())
            .await
            .unwrap();
        assert!(
            matches!(&second, Err(WebSocketError::MessageTooLarge)),
            "{limit:?}: {second:?}"
        );
    }
}

async fn get_raw(address: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    within("the HTTP response", stream.read_to_string(&mut response))
        .await
        .unwrap();

    response
}
