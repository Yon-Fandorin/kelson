use std::{error::Error, pin::pin};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{
        Message as Frame,
        protocol::{Role, frame::coding::CloseCode},
    },
};
use tokio::{io::AsyncReadExt, task::yield_now, time::timeout};

use super::support::maximum_close;
use crate::{
    gate::{GatedConnection, gated_connection, release_writes},
    late_pong::{FIRST_BATCH_BYTES, LATE_PONG_SENT_BYTES, SplitConnection, send_until_late_pong},
    support::{
        PIPE_BYTES, SPARE_POLLS, TIMEOUT, assert_next_frames, close_frame, message_at_small_limit,
        ping, poll_bounded, pong, sample_text,
    },
};

async fn unsplit_with_pending_pongs() -> Result<GatedConnection, Box<dyn Error>> {
    let (mut socket, mut peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES).await?;
    gate.borrow_mut().allowance = Some(LATE_PONG_SENT_BYTES);
    for tag in *b"abc" {
        peer.send(ping(tag)).await?;
        assert!(poll!(pin!(socket.recv_text())).is_pending());
    }

    assert_eq!(gate.borrow().allowance, Some(0));

    Ok((socket, peer, gate))
}

#[tokio::test(start_paused = true)]
async fn unsplit_recv_flushes_the_partial_and_latest_pongs_before_replying_to_close() {
    let (mut socket, mut peer, gate) = unsplit_with_pending_pongs().await.unwrap();
    peer.close(None).await.unwrap();
    {
        let mut read = pin!(socket.recv_text());
        assert!(poll!(&mut read).is_pending());
        release_writes(&gate).unwrap();
        assert_eq!(timeout(TIMEOUT, read).await.unwrap().unwrap(), None);
    }

    assert_next_frames(&mut peer, [pong(b'a'), pong(b'c'), Frame::Close(None)]).await;
    assert!(matches!(socket.close().await, Err(WebSocketError::Closed)));
}

#[tokio::test(start_paused = true)]
async fn unsplit_close_flushes_the_partial_and_latest_pongs_first() {
    let (socket, mut peer, gate) = unsplit_with_pending_pongs().await.unwrap();
    let mut close = pin!(socket.close());
    assert!(poll!(&mut close).is_pending());
    release_writes(&gate).unwrap();
    assert!(poll!(&mut close).is_pending());
    assert_next_frames(&mut peer, [pong(b'a'), pong(b'c'), Frame::Close(None)]).await;
    peer.flush().await.unwrap();
    timeout(TIMEOUT, close).await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn cancelling_an_unsplit_close_reply_releases_the_stream() {
    let (mut socket, mut peer, _gate) = unsplit_with_pending_pongs().await.unwrap();
    peer.close(None).await.unwrap();
    assert!(poll!(pin!(socket.recv_text())).is_pending());
    let mut prefix = Vec::new();
    timeout(TIMEOUT, peer.get_mut().read_to_end(&mut prefix))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prefix.len(), LATE_PONG_SENT_BYTES);
    assert!(matches!(
        socket.recv_text().await,
        Err(WebSocketError::Closed)
    ));
}

// Returns a connection with only the start of its late pong written, whose peer has then sent
// `ping(b'x')` and `ping(b'y')`.
async fn late_pong_then_two_pings() -> Result<SplitConnection, Box<dyn Error>> {
    let ((tx, rx, mut peer, gate), sent) = send_until_late_pong(|gate| {
        gate.allowance = Some(FIRST_BATCH_BYTES + LATE_PONG_SENT_BYTES);
    })
    .await?;
    sent?;
    peer.send(ping(b'x')).await?;
    peer.send(ping(b'y')).await?;

    Ok((tx, rx, peer, gate))
}

#[tokio::test]
async fn pending_pongs_precede_the_reply_to_a_peer_close() {
    timeout(TIMEOUT, check_peer_close_after_pings())
        .await
        .unwrap()
        .unwrap();
}

// Checks pong order before the reply to the peer close while writes are blocked.
async fn check_peer_close_after_pings() -> Result<(), Box<dyn Error>> {
    let (_tx, mut rx, mut peer, gate) = late_pong_then_two_pings().await?;
    peer.close(Some(maximum_close())).await?;
    {
        let mut receive = pin!(rx.recv_text());
        // Read both pings and the close before the release. A release after one poll could still
        // send the pong for `x`.
        for _ in 0..3 + SPARE_POLLS {
            assert!(poll!(receive.as_mut()).is_pending());
            yield_now().await;
        }

        release_writes(&gate)?;
        let received = poll_bounded(receive.as_mut()).await;
        assert!(
            matches!(received, Some(Ok(None))),
            "expected the peer close, got {received:?}"
        );
    }

    let received = poll_bounded(pin!(rx.recv_text())).await;
    assert!(
        matches!(received, Some(Err(WebSocketError::Closed))),
        "expected a closed connection, got {received:?}"
    );

    let (message, _) = message_at_small_limit();
    let frames = [
        Frame::text(message.clone()),
        pong(b'f'),
        pong(b'l'),
        pong(b'y'),
        Frame::Close(Some(maximum_close())),
    ];
    assert_next_frames(&mut peer, frames).await;
    // Both halves are still alive, so the stream can end only if `recv_text` released it.
    let end = poll_bounded(pin!(peer.next())).await;
    assert!(
        matches!(end, Some(None)),
        "the stream did not end, got {end:?}"
    );

    Ok(())
}

#[tokio::test]
async fn pending_pongs_precede_our_close() {
    timeout(TIMEOUT, check_own_close_after_pings())
        .await
        .unwrap()
        .unwrap();
}

// Checks pong order before our close while writes are blocked.
async fn check_own_close_after_pings() -> Result<(), Box<dyn Error>> {
    let (tx, mut rx, mut peer, gate) = late_pong_then_two_pings().await?;
    let notice = sample_text("before_close");
    peer.send(Frame::text(notice.clone())).await?;
    assert_eq!(rx.recv_text().await?, Some(notice));

    let mut close = pin!(tx.close_with(1001, "restarting"));
    assert!(poll!(close.as_mut()).is_pending());
    assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
    release_writes(&gate)?;
    assert!(poll!(close.as_mut()).is_pending());

    let (message, _) = message_at_small_limit();
    let frames = [
        Frame::text(message.clone()),
        pong(b'f'),
        pong(b'l'),
        pong(b'y'),
        close_frame(CloseCode::Away, "restarting"),
    ];
    for frame in frames {
        let received = poll_bounded(pin!(peer.next())).await;
        assert!(
            matches!(&received, Some(Some(Ok(next))) if *next == frame),
            "expected {frame:?}, got {received:?}"
        );
        // The peer has not flushed a close reply.
        assert!(poll!(close.as_mut()).is_pending());
    }

    let flushed = poll_bounded(pin!(peer.flush())).await;
    assert!(
        matches!(flushed, Some(Ok(()))),
        "expected the close reply to be flushed, got {flushed:?}"
    );
    let closed = poll_bounded(close.as_mut()).await;
    assert!(
        matches!(closed, Some(Ok(()))),
        "expected a finished close, got {closed:?}"
    );
    let end = poll_bounded(pin!(peer.next())).await;
    assert!(
        matches!(end, Some(None)),
        "expected the end of the stream, got {end:?}"
    );

    Ok(())
}

#[tokio::test]
async fn cancelling_the_close_reply_closes_the_connection() {
    timeout(TIMEOUT, check_cancelled_close_reply())
        .await
        .unwrap()
        .unwrap();
}

async fn check_cancelled_close_reply() -> Result<(), Box<dyn Error>> {
    let (_tx, mut rx, mut peer, _gate) = late_pong_then_two_pings().await?;
    peer.close(Some(maximum_close())).await?;
    {
        let mut receive = pin!(rx.recv_text());
        for _ in 0..3 + SPARE_POLLS {
            assert!(poll!(receive.as_mut()).is_pending());
            yield_now().await;
        }
    }

    let received = poll_bounded(pin!(rx.recv_text())).await;
    assert!(
        matches!(received, Some(Err(WebSocketError::Closed))),
        "expected a closed connection, got {received:?}"
    );

    Ok(())
}
