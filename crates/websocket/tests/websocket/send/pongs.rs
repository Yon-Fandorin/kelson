use std::{
    error::Error,
    io,
    pin::pin,
    task::{Context, Poll, Waker},
};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{Message as Frame, protocol::Role},
};
use tokio::{io::duplex, task::yield_now, time::timeout};

use crate::{
    gate::{FlushGate, gated_connection, release_writes, update_gate},
    late_pong::{FIRST_BATCH_BYTES, LATE_PONG_SENT_BYTES, send_until_late_pong},
    support::{
        MANY_PINGS, PINGS_PIPE_BYTES, PIPE_BYTES, ROOMY_PIPE_BYTES, SERVER_PONG_BYTES,
        SMALL_LIMIT_BYTES, SPARE_POLLS, TIMEOUT, assert_next_frames, assert_stream_dropped,
        is_io_error, message_at_small_limit, ping, poll_bounded, pong, sample_text, send_pings,
        upgrade,
    },
};

#[tokio::test]
async fn duplex_send_delivers_text_after_one_ping_while_blocked() {
    timeout(TIMEOUT, async {
        let (server, mut client, gate) =
            gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                .await
                .unwrap();
        let outgoing = sample_text("ready");
        let incoming = sample_text("after_ping");
        let (mut tx, mut rx) = server.split();

        gate.borrow_mut().blocked = true;
        let mut send = pin!(tx.send_text(&outgoing));
        assert!(poll!(send.as_mut()).is_pending());
        assert!(gate.borrow().waker.is_some());

        client.send(Frame::Pong(vec![7].into())).await.unwrap();
        client.send(ping(b'p')).await.unwrap();
        client.send(Frame::text(incoming.clone())).await.unwrap();
        assert_eq!(rx.recv_text().await.unwrap(), Some(incoming));
        assert!(poll!(&mut send).is_pending());

        release_writes(&gate).unwrap();
        send.await.unwrap();

        let frames = [Frame::text(outgoing.clone()), pong(b'p')];
        assert_next_frames(&mut client, frames).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_reads_a_large_message_after_many_pings() {
    timeout(TIMEOUT, async {
        let limit = 16384;
        let (socket, mut peer, gate) = gated_connection(Role::Server, limit, PIPE_BYTES)
            .await
            .unwrap();
        let outgoing = sample_text("ready");
        let incoming = "x".repeat(2 * PIPE_BYTES);
        let (mut tx, mut rx) = socket.split();
        gate.borrow_mut().blocked = true;
        let mut send = pin!(tx.send_text(&outgoing));
        assert!(poll!(send.as_mut()).is_pending());
        assert!(gate.borrow().waker.is_some());

        let peer_send = async {
            send_pings(&mut peer, MANY_PINGS).await.unwrap();
            peer.send(Frame::text(incoming.clone())).await.unwrap();
        };

        let ((), received) = tokio::join!(peer_send, rx.recv_text());
        assert_eq!(received.unwrap(), Some(incoming));
        assert!(poll!(&mut send).is_pending());

        release_writes(&gate).unwrap();
        send.await.unwrap();
        let frames = [Frame::text(outgoing.clone()), pong(b'f'), pong(b'l')];
        assert_next_frames(&mut peer, frames).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_delivers_text_and_the_last_pong_under_backpressure() {
    timeout(TIMEOUT, async {
        let (outgoing, limit) = message_at_small_limit();
        let (socket, mut peer, gate) = gated_connection(Role::Server, limit, PINGS_PIPE_BYTES)
            .await
            .unwrap();
        let incoming = sample_text("after_pings");
        let (mut tx, mut rx) = socket.split();

        gate.borrow_mut().blocked = true;
        {
            let mut send = pin!(tx.send_text(&outgoing));
            assert!(poll!(send.as_mut()).is_pending());
            assert!(gate.borrow().waker.is_some());

            send_pings(&mut peer, MANY_PINGS).await.unwrap();
            peer.send(Frame::text(incoming.clone())).await.unwrap();

            assert_eq!(rx.recv_text().await.unwrap(), Some(incoming));
            assert!(poll!(&mut send).is_pending());

            release_writes(&gate).unwrap();
            send.await.unwrap();
        }

        // Drop without further I/O, so only the completed send can have written the last pong.
        drop((tx, rx));

        // Only two replies remain: the send fixes its first batch, and each later reply replaces
        // the one before it.
        let text = Frame::text(outgoing.clone());
        assert_next_frames(&mut peer, [text, pong(b'f'), pong(b'l')]).await;
        assert_stream_dropped(&mut peer).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_finishes_while_pings_keep_arriving() {
    timeout(TIMEOUT, async {
        let message = "x".repeat(5000);
        let (socket, mut peer, gate) = gated_connection(
            Role::Server,
            kelson_websocket::MAX_MESSAGE_SIZE,
            ROOMY_PIPE_BYTES,
        )
        .await
        .unwrap();
        let (mut tx, mut rx) = socket.split();
        gate.borrow_mut().allowance = Some(4096);
        {
            let mut send = pin!(tx.send_text(&message));
            assert!(poll!(send.as_mut()).is_pending());
            // Part of the text frame is written, and the rest waits for more room.
            assert_eq!(gate.borrow().allowance, Some(0));

            let mut sent = None;
            for _ in 0..64 {
                peer.send(ping(b'p')).await.unwrap();
                assert!(poll!(pin!(rx.recv_text())).is_pending());
                update_gate(&gate, |gate| gate.allowance = Some(SERVER_PONG_BYTES)).unwrap();
                if let Poll::Ready(result) = poll!(send.as_mut()) {
                    sent = Some(result);
                    break;
                }

                // A pending round uses its whole allowance.
                assert_eq!(gate.borrow().allowance, Some(0));
                yield_now().await;
            }

            sent.expect("send must finish while pings keep arriving")
                .unwrap();
        }

        release_writes(&gate).unwrap();
        let follow_up = sample_text("follow_up");
        tx.send_text(&follow_up).await.unwrap();
        drop((tx, rx));

        assert_next_frames(&mut peer, [Frame::text(message.clone())]).await;
        loop {
            let frame = peer.next().await.unwrap().unwrap();
            if frame != pong(b'p') {
                assert_eq!(frame, Frame::text(follow_up.clone()));
                break;
            }
        }

        assert_stream_dropped(&mut peer).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_waits_for_the_transport_flush_after_a_ping() {
    timeout(TIMEOUT, async {
        let (socket, mut peer, gate) =
            gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                .await
                .unwrap();
        let message = sample_text("ready");

        let (mut tx, mut rx) = socket.split();
        gate.borrow_mut().flush = FlushGate::Blocked;
        {
            let mut send = pin!(tx.send_text(&message));
            assert!(poll!(send.as_mut()).is_pending());
            peer.send(ping(b'p')).await.unwrap();
            assert!(poll!(pin!(rx.recv_text())).is_pending());
            for _ in 0..1 + SPARE_POLLS {
                assert!(poll!(send.as_mut()).is_pending());
                yield_now().await;
            }

            // The text and the pong reach the peer while the transport flush still waits.
            let frames = [Frame::text(message.clone()), pong(b'p')];
            assert_next_frames(&mut peer, frames).await;
            assert!(poll!(send.as_mut()).is_pending());

            update_gate(&gate, |gate| {
                gate.flush = FlushGate::Failed(io::ErrorKind::BrokenPipe);
            })
            .unwrap();
            let sent = send.await;
            assert!(
                matches!(&sent, Err(error) if is_io_error(error, io::ErrorKind::BrokenPipe)),
                "expected a broken pipe from the transport flush, got {sent:?}"
            );
        }

        assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_keeps_a_late_pong_across_partial_writes() {
    timeout(TIMEOUT, async {
        let (message, _) = message_at_small_limit();
        // Each case gives the write allowance, the flush gate and, if a receive follows, the fill
        // bytes of the pings that the peer sends ahead of its message.
        let cases = [
            // The rest of the late pong stays blocked while the receive reads two more pings.
            (
                FIRST_BATCH_BYTES + LATE_PONG_SENT_BYTES,
                FlushGate::Open,
                Some(b"xy".as_slice()),
            ),
            // The late pong is written in full, and only the transport flush waits.
            (
                FIRST_BATCH_BYTES + SERVER_PONG_BYTES,
                FlushGate::BlockedWhenSpent,
                Some(b"".as_slice()),
            ),
            // The rest of the late pong waits for the next duplex send.
            (
                FIRST_BATCH_BYTES + LATE_PONG_SENT_BYTES,
                FlushGate::Open,
                None,
            ),
        ];

        for (allowance, flush, pings_before_receive) in cases {
            let ((mut tx, mut rx, mut peer, gate), sent) = send_until_late_pong(|gate| {
                gate.allowance = Some(allowance);
                gate.flush = flush;
            })
            .await
            .unwrap();
            let case = format!("allowance {allowance}, pings {pings_before_receive:?}");
            sent.expect(&case);
            assert_eq!(gate.borrow().allowance, Some(0), "{case}");

            let follow_up = sample_text("follow_up");
            let mut replies = vec![pong(b'f'), pong(b'l')];
            if let Some(pings) = pings_before_receive {
                let queued = sample_text("queued");
                for &fill in pings {
                    peer.send(ping(fill)).await.unwrap();
                }

                peer.send(Frame::text(queued.clone())).await.unwrap();
                // The receive reads past the blocked pong before the gate is released.
                assert_eq!(rx.recv_text().await.unwrap(), Some(queued));
                // Only the reply to the latest of those pings is kept.
                replies.extend(pings.last().copied().map(pong));
            }

            release_writes(&gate).unwrap();
            tx.send_text(&follow_up).await.unwrap();
            drop((tx, rx));

            let frames = [Frame::text(message.clone())]
                .into_iter()
                .chain(replies)
                .chain([Frame::text(follow_up.clone())]);
            assert_next_frames(&mut peer, frames).await;
            assert_stream_dropped(&mut peer).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_appends_after_a_partly_written_pong() {
    timeout(TIMEOUT, async {
        let (message, _) = message_at_small_limit();
        let ((mut tx, mut rx, mut peer, gate), sent) = send_until_late_pong(|gate| {
            gate.allowance = Some(FIRST_BATCH_BYTES + LATE_PONG_SENT_BYTES);
        })
        .await
        .unwrap();
        sent.unwrap();
        assert_eq!(gate.borrow().allowance, Some(0));

        let next = sample_text("next");
        let notice = sample_text("during_next");
        let next_sent = {
            let mut send = pin!(tx.send_text(&next));
            assert!(poll!(send.as_mut()).is_pending());

            peer.send(ping(b'n')).await.unwrap();
            peer.send(Frame::text(notice.clone())).await.unwrap();
            assert_eq!(rx.recv_text().await.unwrap(), Some(notice));

            release_writes(&gate).unwrap();

            poll_bounded(send.as_mut()).await
        };

        next_sent
            .expect("send must finish once writes are released")
            .unwrap();
        drop((tx, rx));

        let frames = [
            Frame::text(message.clone()),
            pong(b'f'),
            pong(b'l'),
            Frame::text(next.clone()),
            pong(b'n'),
        ];
        assert_next_frames(&mut peer, frames).await;
        assert_stream_dropped(&mut peer).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_reports_a_failed_late_pong_write() {
    timeout(TIMEOUT, async {
        let (message, _) = message_at_small_limit();
        // The first batch is longer than a pong, so only the write of the late pong is reset.
        let ((_tx, mut rx, mut peer, gate), sent) = send_until_late_pong(|gate| {
            gate.reset_write_len = Some(SERVER_PONG_BYTES);
        })
        .await
        .unwrap();
        assert!(
            matches!(&sent, Err(error) if is_io_error(error, io::ErrorKind::ConnectionReset)),
            "expected a connection reset for the late pong write, got {sent:?}"
        );
        assert_eq!(gate.borrow().reset_write_len, None);
        let received = poll_bounded(pin!(rx.recv_text())).await;
        assert!(
            matches!(received, Some(Err(WebSocketError::Closed))),
            "expected a closed connection, got {received:?}"
        );

        let text = Frame::text(message.clone());
        assert_next_frames(&mut peer, [text, pong(b'f')]).await;
        // Both halves are still alive, so the stream can end only if the failed send released it.
        assert_stream_dropped(&mut peer).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn recv_drains_a_half_duplex_peer_after_a_duplex_send() {
    timeout(TIMEOUT, async {
        // The pipe holds either the frame of a 383-byte message, or the frame of a 256-byte
        // message with one pong behind it.
        let (server, client) = duplex(387);
        let (mut server, mut client) = upgrade(server, client).await.unwrap();
        let filler = "x".repeat(383);
        let outgoing = "x".repeat(256);
        let incoming = "x".repeat(1024);
        let sent = poll_bounded(pin!(server.send_text(&filler))).await;
        assert!(
            matches!(sent, Some(Ok(()))),
            "expected a finished send, got {sent:?}"
        );

        let (mut tx, mut rx) = server.split();
        let peer_send = {
            let mut send = pin!(tx.send_text(&outgoing));
            assert!(poll!(send.as_mut()).is_pending());
            client.send(ping(b'f')).await.unwrap();
            client.send(ping(b'l')).await.unwrap();
            let mut read = pin!(rx.recv_text());
            for _ in 0..2 + SPARE_POLLS {
                assert!(poll!(&mut read).is_pending());
                assert!(poll!(send.as_mut()).is_pending());
                yield_now().await;
            }

            assert_next_frames(&mut client, [Frame::text(filler.clone())]).await;
            let mut peer_send = Box::pin(client.send(Frame::text(incoming.clone())));
            assert!(poll!(peer_send.as_mut()).is_pending());
            let sent = poll_bounded(send.as_mut()).await;
            assert!(
                matches!(sent, Some(Ok(()))),
                "expected a finished duplex send, got {sent:?}"
            );

            peer_send
        };

        // The peer reads nothing until its message is sent.
        let (received, peer_sent) = poll_bounded(pin!(async {
            tokio::join!(biased; rx.recv_text(), peer_send)
        }))
        .await
        .expect("both the receive and the peer's send must finish");
        peer_sent.unwrap();
        assert_eq!(received.unwrap(), Some(incoming));

        let frames = [Frame::text(outgoing.clone()), pong(b'f')];
        assert_next_frames(&mut client, frames).await;
        let follow_up = sample_text("follow_up");
        let sent = poll_bounded(pin!(tx.send_text(&follow_up))).await;
        assert!(
            matches!(sent, Some(Ok(()))),
            "expected a finished send, got {sent:?}"
        );
        drop((tx, rx));

        let frames = [pong(b'l'), Frame::text(follow_up.clone())];
        assert_next_frames(&mut client, frames).await;
        assert_stream_dropped(&mut client).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cancelled_receive_keeps_pongs_before_a_duplex_send() {
    timeout(TIMEOUT, async {
        for role in [Role::Server, Role::Client] {
            for allowance in [0, LATE_PONG_SENT_BYTES] {
                check_pongs_before_a_duplex_send(role, allowance)
                    .await
                    .unwrap();
            }
        }
    })
    .await
    .unwrap();
}

// Cancels a receive after each of three pings while the first pong is blocked.
// The next duplex send must write the first and last replies before its message.
async fn check_pongs_before_a_duplex_send(
    role: Role,
    allowance: usize,
) -> Result<(), Box<dyn Error>> {
    let case = format!("{role:?}, allowance {allowance}");
    let (message, limit) = message_at_small_limit();
    let (socket, mut peer, gate) = gated_connection(role, limit, PIPE_BYTES).await?;
    let (mut tx, mut rx) = socket.split();
    gate.borrow_mut().allowance = Some(allowance);
    let mut context = Context::from_waker(Waker::noop());
    for fill in *b"abc" {
        peer.send(ping(fill)).await?;
        assert!(
            pin!(rx.recv_text()).poll(&mut context).is_pending(),
            "{case}"
        );
    }

    // The first pong is blocked with no write allowance left, and its write holds the waker.
    assert_eq!(gate.borrow().allowance, Some(0), "{case}");
    assert!(gate.borrow().waker.is_some(), "{case}");

    let large = "x".repeat(SMALL_LIMIT_BYTES + 1);
    let rejected = poll_bounded(pin!(tx.send_text(large))).await;

    assert!(
        matches!(rejected, Some(Err(WebSocketError::SendTooLarge))),
        "{case}: expected a size error, got {rejected:?}"
    );

    let notice = sample_text("during_send");
    let mut send = Box::pin(tx.send_text(&message));
    assert!(poll!(send.as_mut()).is_pending(), "{case}");
    // The pongs queued ahead of the message no longer wait. If the connection still counted one as
    // waiting, the reply to `o` would replace the reply to `n`. One ping alone cannot show that.
    peer.send(ping(b'n')).await?;
    peer.send(ping(b'o')).await?;
    peer.send(Frame::text(notice.clone())).await?;
    assert_eq!(rx.recv_text().await?, Some(notice), "{case}");

    release_writes(&gate)?;
    let sent = poll_bounded(send.as_mut()).await;
    assert!(
        matches!(sent, Some(Ok(()))),
        "{case}: expected a finished duplex send, got {sent:?}"
    );
    drop(send);
    drop((tx, rx));

    // Compare the frames here so a failure names the case.
    for frame in [
        pong(b'a'),
        pong(b'c'),
        Frame::text(message.clone()),
        pong(b'n'),
        pong(b'o'),
    ] {
        let received = peer.next().await;
        assert!(
            matches!(&received, Some(Ok(next)) if *next == frame),
            "{case}: expected {frame:?}, got {received:?}"
        );
    }

    assert_stream_dropped(&mut peer).await;

    Ok(())
}
