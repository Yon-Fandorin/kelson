use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use kelson_websocket::{WebSocketError, tungstenite::Message as Frame};
use tokio::{
    runtime::Builder,
    time::{Instant, timeout},
};

use super::support::{HOUR, LIMIT};
use crate::support::{connect, sample_text};

#[test]
fn a_runtime_without_a_time_driver_still_exchanges_messages() {
    let runtime = Builder::new_current_thread().build().unwrap();

    runtime.block_on(async {
        let (mut server, mut peer) = connect().await.unwrap();
        let note = sample_text("note");
        peer.send(Frame::text(note.clone())).await.unwrap();
        assert_eq!(server.recv_text().await.unwrap(), Some(note.clone()));
        server.send_text(&note).await.unwrap();
        assert_eq!(
            peer.next().await.unwrap().unwrap(),
            Frame::text(note.clone())
        );
        let close = async { while peer.next().await.is_some() {} };
        let (closed, ()) = tokio::join!(server.close(), close);
        closed.unwrap();
    });
}

#[test]
#[should_panic(expected = "timers are disabled")]
fn keep_alive_needs_a_time_driver() {
    let runtime = Builder::new_current_thread().build().unwrap();

    runtime.block_on(async {
        let (server, _peer) = connect().await.unwrap();
        drop(server.keep_alive_timeout(LIMIT));
    });
}

#[tokio::test(start_paused = true)]
async fn a_tiny_limit_ends_the_connection_at_once() {
    for limit in [Duration::ZERO, Duration::from_nanos(1)] {
        let (server, _peer) = connect().await.unwrap();
        let mut server = server.keep_alive_timeout(limit);
        let started = Instant::now();

        let received = timeout(HOUR, server.recv_text()).await.unwrap();

        assert!(
            matches!(received, Err(WebSocketError::TimedOut)),
            "{limit:?}: {received:?}"
        );
        assert!(
            started.elapsed() <= Duration::from_millis(10),
            "{limit:?}: {:?}",
            started.elapsed()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_huge_limit_keeps_the_connection() {
    for limit in [Duration::MAX, Duration::from_secs(u64::MAX / 2)] {
        let (server, mut peer) = connect().await.unwrap();
        let mut server = server.keep_alive_timeout(limit);

        let quiet = timeout(HOUR, server.recv_text()).await;

        assert!(quiet.is_err(), "{limit:?}: {quiet:?}");
        server.send_text(sample_text("note")).await.unwrap();
        assert_eq!(
            peer.next().await.unwrap().unwrap(),
            Frame::text(sample_text("note"))
        );
    }
}
