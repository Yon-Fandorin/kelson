//! JSON-RPC peers on an axum route.

#![cfg(test)]

use std::time::Duration;

use kelson_jsonrpc::{
    Connection, Incoming,
    websocket::{
        self, Upgraded, WebSocket, WebSocketUpgrade, allows_origin,
        axum::{
            self, Router,
            http::{HeaderMap, StatusCode},
            response::IntoResponse,
            routing::get,
        },
        tungstenite::ClientRequestBuilder,
    },
};
use tokio::{net::TcpListener, sync::mpsc, time::timeout};

const TIMEOUT: Duration = Duration::from_secs(5);
const ORIGIN: &str = "https://app.example.org";

#[tokio::test]
async fn either_peer_can_call_after_the_handler_checks_the_origin() {
    timeout(TIMEOUT, async {
        let (url, mut accepted) = listen().await;
        let request =
            |origin| ClientRequestBuilder::new(url.parse().unwrap()).with_header("Origin", origin);
        let denied = websocket::connect(request("https://other.example.org"))
            .await
            .unwrap_err();
        assert_eq!(denied.upgrade_status(), Some(403));
        let query = websocket::connect(format!("{url}?token=x"))
            .await
            .unwrap_err();
        assert_eq!(query.upgrade_status(), Some(403));

        let client =
            Connection::from_websocket(websocket::connect(request(ORIGIN)).await.unwrap()).unwrap();
        let socket = accepted.recv().await.unwrap();
        let server =
            Connection::from_websocket(socket.keep_alive_timeout(Duration::from_secs(30))).unwrap();
        tokio::join!(
            call_and_answer(&client, "ask_server", "ask_client"),
            call_and_answer(&server, "ask_client", "ask_server"),
        );
    })
    .await
    .unwrap();
}

async fn call_and_answer(peer: &Connection, outgoing: &str, incoming: &str) {
    let answer = async {
        let Incoming::Request { id, method, .. } = peer.recv().await.unwrap() else {
            panic!("expected a request");
        };
        assert_eq!(method, incoming);
        peer.respond(id, Ok(method)).await.unwrap();
    };

    let (reply, ()) = tokio::join!(peer.call::<String>(outgoing, ()), answer);
    assert_eq!(reply.unwrap(), outgoing);
}

async fn listen() -> (String, mpsc::Receiver<WebSocket<Upgraded>>) {
    let (tx, rx) = mpsc::channel(1);
    let route = get(
        move |headers: HeaderMap, upgrade: WebSocketUpgrade| async move {
            if !allows_origin(&headers, &[ORIGIN.parse().unwrap()]) {
                return StatusCode::FORBIDDEN.into_response();
            }

            upgrade.on_upgrade(move |socket| async move {
                tx.send(socket).await.unwrap();
            })
        },
    );
    let app = Router::new().route("/rpc", route);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/rpc", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    (url, rx)
}
