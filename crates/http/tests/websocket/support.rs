use std::{net::SocketAddr, time::Duration};

use axum::{Router, http::StatusCode, routing::get};
use futures_util::{SinkExt, StreamExt};
use kelson_http::{
    Http,
    lifecycle::Handle,
    websocket::{Upgrade, Upgraded, WebSocket},
};
use tokio::{
    net::{TcpListener, TcpStream},
    time,
};
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite};

pub fn routes() -> Router {
    Router::new().route("/", get(|| async { "ok" })).route(
        "/rpc",
        get(|upgrade: Upgrade| async move { upgrade.on_upgrade(echo) }),
    )
}

// Echoes text until the server stops.
pub async fn echo(mut socket: WebSocket<Upgraded>, lifecycle: Handle) {
    loop {
        let message = tokio::select! {
            () = lifecycle.closed() => break,
            message = socket.recv_text() => message,
        };

        let Ok(Some(message)) = message else {
            return;
        };

        if socket.send_text(message).await.is_err() {
            return;
        }
    }

    let _ = socket.close_with(1001, "server shutting down").await;
}

pub async fn serve(routes: Router, lifecycle: Handle) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Http::new(routes).into_router(lifecycle);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    address
}

pub async fn connect(address: SocketAddr, path: &str) -> WebSocketStream<TcpStream> {
    let stream = TcpStream::connect(address).await.unwrap();
    let handshake = client_async(format!("ws://{address}{path}"), stream);
    let (client, response) = within("the upgrade response", handshake).await.unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);

    client
}

pub async fn exchange(client: &mut WebSocketStream<TcpStream>, text: &str) -> String {
    client.send(tungstenite::Message::text(text)).await.unwrap();
    let reply = async {
        loop {
            match client.next().await.unwrap().unwrap() {
                tungstenite::Message::Text(text) => return text.to_string(),
                tungstenite::Message::Ping(_) | tungstenite::Message::Pong(_) => {},
                other => panic!("unexpected frame {other:?}"),
            }
        }
    };

    within("the reply", reply).await
}

// Reports which step timed out if the test stops making progress.
pub async fn within<T>(step: &str, future: impl Future<Output = T>) -> T {
    time::timeout(Duration::from_secs(30), future)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {step}"))
}
