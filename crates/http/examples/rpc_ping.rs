//! A JSON-RPC route on [`Upgrade`] that pings its clients and gives up on a
//! silent one. It answers each request with its own params.
//!
//! Run `cargo run -p kelson-http --example rpc_ping --features websocket`. It
//! serves `ws://127.0.0.1:8080/rpc` without any authentication, so keep it on
//! this machine.
//!
//! The loop checks for shutdown while waiting for a message. When admission
//! closes, it tries to send code 1001. A blocked send can keep the loop from
//! reaching that check before the shutdown deadline. This `main` never closes
//! admission, so Ctrl+C ends the process immediately.

use std::{io, time::Duration};

use kelson_http::{
    Http, Origin,
    axum::{
        Router,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::get,
    },
    lifecycle::{Handle, Lifecycle},
    websocket::{Upgrade, Upgraded, WebSocket, allows_origin},
};
use kelson_jsonrpc::{Message, decode, encode};
use tokio::time::timeout;

/// Time without progress before the server gives up on a client.
///
/// Allow for the client's slowest request, since it answers pings only while it
/// reads, and for the largest message on the slowest link.
/// A 4 MiB message takes 128 seconds at 32 KiB per second.
pub const SILENCE_LIMIT: Duration = Duration::from_secs(300);

/// Returns the router with the route `/rpc`.
pub fn routes() -> Router {
    Router::new().route("/rpc", get(rpc))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    Http::new(routes())
        .serve(([127, 0, 0, 1], 8080).into(), lifecycle.handle())
        .await
}

async fn rpc(headers: HeaderMap, upgrade: Upgrade) -> Response {
    // Also check who the caller is here. A service reads its allowed origins at startup.
    let app = "https://app.example".parse::<Origin>();
    if !app.is_ok_and(|app| allows_origin(&headers, &[app])) {
        return StatusCode::FORBIDDEN.into_response();
    }

    upgrade.on_upgrade(serve)
}

async fn serve(socket: WebSocket<Upgraded>, lifecycle: Handle) {
    let mut socket = socket.keep_alive_timeout(SILENCE_LIMIT);
    loop {
        let message = tokio::select! {
            biased;
            () = lifecycle.closed() => break,
            message = socket.recv_text() => message,
        };

        // Any error ends the connection, even a message that does not decode.
        let Ok(Some(text)) = message else {
            return;
        };

        let Ok(message) = decode(text.as_bytes()) else {
            return;
        };
        if let Message::Request { id, params, .. } = message {
            let reply = Message::Success {
                id,
                result: params.unwrap_or_default(),
            };

            let Ok(text) = encode(&reply) else { return };
            if socket.send_text(text).await.is_err() {
                return;
            }
        }
    }

    // Leave time for shutdown even if the client never answers the close.
    let close = socket.close_with(1001, "server shutting down");
    let _ = timeout(Duration::from_secs(1), close).await;
}
