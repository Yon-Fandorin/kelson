use std::{error::Error, time::Duration};

use futures_util::StreamExt;
use kelson_websocket::{WebSocket, WebSocketError, tungstenite::Message as Frame};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, BufStream, duplex},
    time::{Instant, sleep, timeout},
};

use super::support::{
    BUFFER_BYTES, HOUR, LIMIT, Sender, assert_after, filler, keep_alive_ping, send_as,
};
use crate::support::{PIPE_BYTES, connect, upgrade};

// A pause in polling earns the peer one more ping in a silence, not one at every late look.
#[tokio::test(start_paused = true)]
async fn a_dead_peer_is_dropped_although_the_receive_is_polled_only_now_and_then() {
    for pause in [2, 4, 7, 10, 20].map(Duration::from_secs) {
        // The pings find room in the pipe, or they do not.
        for full in [false, true] {
            let (server, _peer) = connect().await.unwrap();
            assert_dropped_between_pauses(server, pause, full)
                .await
                .unwrap();

            let (server, client) = duplex(PIPE_BYTES);
            let server = BufStream::with_capacity(PIPE_BYTES, BUFFER_BYTES, server);
            let (server, _peer) = upgrade(server, client).await.unwrap();
            assert_dropped_between_pauses(server, pause, full)
                .await
                .unwrap();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_receive_after_a_long_pause_pings_before_it_gives_up() {
    // Poll for the first time after the pause, or pause before or after the first ping.
    for before_pause in [
        Duration::ZERO,
        Duration::from_secs(1),
        LIMIT / 2 + Duration::from_secs(1),
    ] {
        let (server, mut peer) = connect().await.unwrap();
        let mut server = server.keep_alive_timeout(LIMIT);
        if !before_pause.is_zero() {
            let early = timeout(before_pause, server.recv_text()).await;
            assert!(early.is_err(), "{early:?}");
        }

        sleep(HOUR).await;

        let resumed = Instant::now();
        let received = timeout(HOUR, server.recv_text()).await.unwrap();

        assert!(
            matches!(received, Err(WebSocketError::TimedOut)),
            "{before_pause:?}: {received:?}"
        );
        assert_after(resumed.elapsed(), LIMIT / 2);
        // The server sends one unmasked ping after the pause. It also sends one before the
        // pause if more than half the limit has elapsed.
        let mut written = Vec::new();
        let read = peer.get_mut().read_to_end(&mut written);
        timeout(HOUR, read).await.unwrap().unwrap();
        let pings = if before_pause > LIMIT / 2 { 2 } else { 1 };
        assert_eq!(written, [0x89, 0x00].repeat(pings), "{before_pause:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_peer_that_answers_after_a_long_pause_stays_connected() {
    let (server, mut peer) = connect().await.unwrap();
    let mut server = server.keep_alive_timeout(LIMIT);

    // The answers start a new silence, which forgives a pause again.
    for round in 0..2 {
        let early = timeout(LIMIT / 2 + Duration::from_secs(1), server.recv_text()).await;
        assert!(early.is_err(), "{round}: {early:?}");
        sleep(HOUR).await;

        let answer = async {
            sleep(Duration::from_secs(10)).await;
            while let Some(frame) = peer.next().await {
                assert_eq!(frame.unwrap(), keep_alive_ping());
            }
        };

        let quiet = timeout(HOUR, async { tokio::join!(server.recv_text(), answer) }).await;

        assert!(quiet.is_err(), "{round}: {quiet:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_send_after_a_long_pause_gives_the_peer_time_to_read() {
    for sender in [Sender::Send, Sender::Split] {
        let (server, mut peer) = connect().await.unwrap();
        let mut server = server.keep_alive_timeout(LIMIT);
        let early = timeout(LIMIT / 2 + Duration::from_secs(1), server.recv_text()).await;
        assert!(early.is_err(), "{early:?}");
        sleep(HOUR).await;
        let large = "x".repeat(2 * PIPE_BYTES);
        let read = async {
            sleep(Duration::from_secs(5)).await;
            // The first ping must precede the message.
            assert_eq!(peer.next().await.unwrap().unwrap(), keep_alive_ping());
            assert_eq!(
                peer.next().await.unwrap().unwrap(),
                Frame::text(large.clone())
            );
        };

        let both = async { tokio::join!(send_as(server, &large, sender), read) };
        let (sent, ()) = timeout(HOUR, both).await.unwrap();

        sent.unwrap_or_else(|error| panic!("{sender:?}: {error:?}"));
    }
}

// Polls a receive for 10 ms after each `pause`, with a peer that reads nothing. With `full`, one
// byte of room is left for the pings.
async fn assert_dropped_between_pauses<S: AsyncRead + AsyncWrite + Unpin>(
    server: WebSocket<S>,
    pause: Duration,
    full: bool,
) -> Result<(), Box<dyn Error>> {
    let mut server = server.keep_alive_timeout(LIMIT);
    if full {
        server.send_text(filler()).await?;
    }

    let started = Instant::now();

    let received = loop {
        if let Ok(received) = timeout(Duration::from_millis(10), server.recv_text()).await {
            break received;
        }

        assert!(started.elapsed() <= LIMIT * 3, "{pause:?} {full}");
        sleep(pause).await;
    };

    assert!(
        matches!(received, Err(WebSocketError::TimedOut)),
        "{pause:?} {full}: {received:?}"
    );

    Ok(())
}
