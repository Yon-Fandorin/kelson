use futures_util::StreamExt;
use kelson_websocket::WebSocketError;
use tokio::{
    io::{AsyncReadExt, duplex},
    time::{Instant, timeout},
};

use super::support::{HOUR, LIMIT, assert_after, connect_both, keep_alive_ping};
use crate::support::{PIPE_BYTES, connect, sample_text};

#[tokio::test(start_paused = true)]
async fn a_silent_peer_is_pinged_at_half_of_the_limit_and_dropped_at_its_end() {
    let (server, mut peer) = connect().await.unwrap();
    let mut server = server.keep_alive_timeout(LIMIT);
    let started = Instant::now();

    let pinged = async {
        let frame = peer.next().await.unwrap().unwrap();

        (frame, started.elapsed())
    };

    let both = async { tokio::join!(server.recv_text(), pinged) };
    let (received, (frame, at)) = timeout(HOUR, both).await.unwrap();

    assert!(
        matches!(received, Err(WebSocketError::TimedOut)),
        "{received:?}"
    );
    assert_after(started.elapsed(), LIMIT);
    assert_eq!(frame, keep_alive_ping());
    assert_after(at, LIMIT / 2);
    let mut tail = Vec::new();
    peer.get_mut().read_to_end(&mut tail).await.unwrap();
    assert!(tail.is_empty(), "{tail:?}");

    // The connection is gone, and only one call reports why.
    let later = server.recv_text().await;
    assert!(matches!(later, Err(WebSocketError::Closed)), "{later:?}");
    let sent = server.send_text(sample_text("late")).await;
    assert!(matches!(sent, Err(WebSocketError::Closed)), "{sent:?}");
}

#[tokio::test(start_paused = true)]
async fn a_peer_that_answers_pings_keeps_a_quiet_connection_for_an_hour() {
    let (server, mut peer) = connect().await.unwrap();
    let mut server = server.keep_alive_timeout(LIMIT);
    let mut pings = 0;
    let answer = async {
        while let Some(frame) = peer.next().await {
            assert_eq!(frame.unwrap(), keep_alive_ping());
            pings += 1;
        }
    };

    let quiet = timeout(HOUR, async { tokio::join!(server.recv_text(), answer) }).await;

    assert!(quiet.is_err(), "{quiet:?}");
    // The server sends a ping every 15 seconds while the peer only replies.
    assert!((239..=240).contains(&pings), "{pings}");
}

#[tokio::test(start_paused = true)]
async fn a_client_pings_a_quiet_server_and_gives_up_on_a_silent_one() {
    let (server, client) = duplex(PIPE_BYTES);
    let (mut server, client) = connect_both(server, client).await.unwrap();
    let mut client = client.keep_alive_timeout(LIMIT);

    // The server answers pings but has no keep-alive of its own.
    let quiet = timeout(HOUR, async {
        tokio::join!(server.recv_text(), client.recv_text())
    })
    .await;
    assert!(quiet.is_err(), "{quiet:?}");

    // A server that stops reading answers no ping.
    let started = Instant::now();
    let received = timeout(HOUR, client.recv_text()).await.unwrap();
    assert!(
        matches!(received, Err(WebSocketError::TimedOut)),
        "{received:?}"
    );
    assert!(started.elapsed() <= LIMIT, "{:?}", started.elapsed());
}

#[tokio::test(start_paused = true)]
async fn a_connection_without_keep_alive_never_pings_or_gives_up() {
    let (mut server, mut peer) = connect().await.unwrap();

    let quiet = timeout(HOUR, async {
        tokio::join!(server.recv_text(), peer.next())
    })
    .await;

    assert!(quiet.is_err(), "{quiet:?}");
}
