use std::pin::pin;

use futures_util::{SinkExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{Message as Frame, protocol::Role},
};
use tokio::{
    io::{BufStream, duplex},
    time::{Instant, sleep, timeout},
};

use super::support::{BUFFER_BYTES, HOUR, LIMIT, Sender, assert_after, filler, send_as};
use crate::{
    gate::{gated_connection, release_writes},
    support::{PIPE_BYTES, TIMEOUT, assert_next_frames, connect, upgrade},
};

#[tokio::test(start_paused = true)]
async fn a_ping_deadline_cannot_skip_a_blocked_close() {
    for role in [Role::Server, Role::Client] {
        for split in [false, true] {
            for peer_first in [false, true] {
                let (socket, mut peer, gate) =
                    gated_connection(role, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                        .await
                        .unwrap();
                let socket = socket.keep_alive_timeout(LIMIT);
                gate.borrow_mut().blocked = true;
                let mut close = pin!(async {
                    if split {
                        socket.split().0.close().await
                    } else {
                        socket.close().await
                    }
                });
                assert!(poll!(&mut close).is_pending());
                sleep(LIMIT * 2 / 3).await;
                assert!(poll!(&mut close).is_pending());

                if peer_first {
                    peer.close(None).await.unwrap();
                    assert!(poll!(&mut close).is_pending());
                }

                release_writes(&gate).unwrap();
                let handshake = async {
                    assert_next_frames(&mut peer, [Frame::Close(None)]).await;
                    if !peer_first {
                        peer.flush().await.unwrap();
                    }
                };
                let both = async { tokio::join!(close, handshake) };
                let (closed, ()) = timeout(TIMEOUT, both).await.unwrap();
                closed.unwrap();
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_close_that_the_peer_never_answers_ends_after_the_limit() {
    // The pipe has room for the whole close frame or just its first byte.
    for (full, with_code) in [(false, false), (true, false), (false, true), (true, true)] {
        let (server, _peer) = connect().await.unwrap();
        let mut server = server.keep_alive_timeout(LIMIT);
        if full {
            server.send_text(filler()).await.unwrap();
        }

        let started = Instant::now();

        let close = async {
            if with_code {
                server.close_with(1001, "restarting").await
            } else {
                server.close().await
            }
        };

        let closed = timeout(HOUR, close).await.unwrap();

        assert!(
            matches!(closed, Err(WebSocketError::TimedOut)),
            "full {full}, with code {with_code}: {closed:?}"
        );
        assert_after(started.elapsed(), LIMIT);
    }
}

#[tokio::test(start_paused = true)]
async fn a_close_reply_that_the_peer_never_reads_ends_after_the_limit() {
    for sending in [false, true] {
        let (server, mut peer) = connect().await.unwrap();
        let mut server = server.keep_alive_timeout(LIMIT);
        if !sending {
            // Leave only one byte of room so the close reply cannot fit.
            server.send_text(filler()).await.unwrap();
        }

        let started = Instant::now();
        let close = async {
            peer.send(Frame::Close(None)).await.unwrap();

            peer
        };

        let end = async {
            if sending {
                let large = "x".repeat(2 * PIPE_BYTES);

                send_as(server, &large, Sender::Split).await
            } else {
                server.recv_text().await.map(drop)
            }
        };

        let both = async { tokio::join!(end, close) };
        let (ended, _peer) = timeout(HOUR, both).await.unwrap();

        assert!(
            matches!(ended, Err(WebSocketError::TimedOut)),
            "sending {sending}: {ended:?}"
        );
        assert_after(started.elapsed(), LIMIT);
    }
}

#[tokio::test(start_paused = true)]
async fn a_close_reply_held_by_the_transport_ends_after_the_limit() {
    let (server, client) = duplex(PIPE_BYTES);
    // The close handshake of a server ends without flushing this buffer.
    let server = BufStream::with_capacity(PIPE_BYTES, BUFFER_BYTES, server);
    let (server, mut peer) = upgrade(server, client).await.unwrap();
    let mut server = server.keep_alive_timeout(LIMIT);
    server.send_text(filler()).await.unwrap();
    let started = Instant::now();
    peer.send(Frame::Close(None)).await.unwrap();

    let ended = timeout(HOUR, server.recv_text()).await.unwrap();

    assert!(matches!(ended, Err(WebSocketError::TimedOut)), "{ended:?}");
    assert_after(started.elapsed(), LIMIT);
}
