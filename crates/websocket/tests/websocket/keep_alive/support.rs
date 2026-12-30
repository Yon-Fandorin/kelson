use std::time::Duration;

use kelson_websocket::{WebSocket, WebSocketError, tungstenite::Message as Frame};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::support::{ALLOWED, PIPE_BYTES, request};

// The limit that the connections under test keep. They ping after half of it.
pub const LIMIT: Duration = Duration::from_secs(30);

// Longer than anything here takes. A wait that a broken keep-alive never ends fails at this.
pub const HOUR: Duration = Duration::from_secs(3600);

// What a transport with a buffer of its own holds, as a TLS stream does with its 64 KiB.
pub const BUFFER_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug)]
pub enum Sender {
    Send,
    Split,
}

pub fn keep_alive_ping() -> Frame {
    Frame::Ping(Default::default())
}

// Returns a message whose frame leaves one byte of room in the empty pipe.
pub fn filler() -> String {
    // A server frame of this size has a header of four bytes.
    "x".repeat(PIPE_BYTES - 5)
}

// Asserts that `elapsed` is `expected`, give or take the rounding of Tokio's timer.
pub fn assert_after(elapsed: Duration, expected: Duration) {
    assert!(
        (expected..=expected + Duration::from_millis(10)).contains(&elapsed),
        "{elapsed:?} instead of {expected:?}"
    );
}

// Upgrades a server and a client over the two streams.
pub async fn connect_both<S, C>(
    server: S,
    client: C,
) -> Result<(WebSocket<S>, WebSocket<C>), WebSocketError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    C: AsyncRead + AsyncWrite + Unpin,
{
    let (accepted, connected) = tokio::join!(
        WebSocket::accept(server, &ALLOWED),
        kelson_websocket::Connector::default().connect_stream(client, request()),
    );

    Ok((accepted?, connected?))
}

pub async fn send_as<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: WebSocket<S>,
    message: &str,
    sender: Sender,
) -> Result<(), WebSocketError> {
    match sender {
        Sender::Send => socket.send_text(message).await,
        Sender::Split => {
            let (mut tx, mut rx) = socket.split();
            tokio::select! {
                biased;
                sent = tx.send_text(message) => sent,
                received = rx.recv_text() => panic!("unexpected input during send {received:?}"),
            }
        },
    }
}
