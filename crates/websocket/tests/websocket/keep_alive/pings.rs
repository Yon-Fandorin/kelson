use std::{
    io,
    pin::{Pin, pin},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::tungstenite::{Message as Frame, protocol::Role};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, DuplexStream, ReadBuf, duplex},
    time::{sleep, timeout},
};

use super::support::{HOUR, LIMIT, Sender, connect_both, filler, keep_alive_ping, send_as};
use crate::{
    gate::{gated_connection, update_gate},
    support::{PIPE_BYTES, connect, is_io_error, sample_text, upgrade},
};

#[tokio::test(start_paused = true)]
async fn a_ping_follows_a_message_that_is_only_partly_written() {
    for sender in [Sender::Send, Sender::Split] {
        let (server, mut peer) = connect().await.unwrap();
        let server = server.keep_alive_timeout(LIMIT);
        let large = "x".repeat(8 * PIPE_BYTES);
        // The peer reads nothing until the ping is due.
        let read = async {
            sleep(Duration::from_secs(20)).await;

            [peer.next().await, peer.next().await].map(|frame| frame.unwrap().unwrap())
        };

        let both = async { tokio::join!(send_as(server, &large, sender), read) };
        let (sent, frames) = timeout(HOUR, both).await.unwrap();

        sent.unwrap();
        assert_eq!(
            frames,
            [Frame::text(large.clone()), keep_alive_ping()],
            "{sender:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_reset_flushing_a_keep_alive_ping_fails_the_send() {
    for sender in [Sender::Send, Sender::Split] {
        let (server, _peer, gate) =
            gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                .await
                .unwrap();
        let server = server.keep_alive_timeout(LIMIT);
        gate.borrow_mut().blocked = true;
        let note = sample_text("pending");
        let mut send = pin!(send_as(server, &note, sender));
        assert!(poll!(&mut send).is_pending());
        sleep(LIMIT / 2).await;
        assert!(poll!(&mut send).is_pending());
        update_gate(&gate, |gate| {
            gate.blocked = false;
            gate.reset_next_write = true;
        })
        .unwrap();
        let sent = send.await;
        assert!(
            matches!(&sent, Err(error) if is_io_error(error, io::ErrorKind::ConnectionReset)),
            "{sent:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_ping_cut_off_by_a_cancelled_receive_is_finished_by_the_next() {
    let (server, mut peer) = connect().await.unwrap();
    let mut server = server.keep_alive_timeout(LIMIT);
    // One byte of room is left, so the ping of second 15 stays half written.
    server.send_text(filler()).await.unwrap();
    let early = timeout(Duration::from_secs(20), server.recv_text()).await;
    assert!(early.is_err(), "{early:?}");

    let mut pings = 0;
    let answer = async {
        assert_eq!(peer.next().await.unwrap().unwrap(), Frame::text(filler()));
        while let Some(frame) = peer.next().await {
            assert_eq!(frame.unwrap(), keep_alive_ping());
            pings += 1;
        }
    };

    let quiet = timeout(LIMIT * 3, async {
        tokio::join!(server.recv_text(), answer)
    })
    .await;

    assert!(quiet.is_err(), "{quiet:?}");
    assert!(pings >= 5, "{pings}");
}

// A stream under flow control, such as one of HTTP/2, can take half of a ping and hold back its
// flush from then on. The rest of the ping must outlive the replies that later pings of the peer
// replace.
#[tokio::test(start_paused = true)]
async fn a_partly_written_ping_survives_later_pings_of_the_peer() {
    let (server, client) = duplex(PIPE_BYTES);
    let held = Arc::new(AtomicBool::new(false));
    let server = Stalling {
        inner: server,
        held: Arc::clone(&held),
    };
    let (server, mut peer) = upgrade(server, client).await.unwrap();
    let mut server = server.keep_alive_timeout(LIMIT);
    // One byte of room is left, so half of the reply to the ping of the peer goes out, and the
    // ping of second 15 waits behind it.
    server.send_text(filler()).await.unwrap();
    peer.send(keep_alive_ping()).await.unwrap();
    let early = timeout(Duration::from_secs(20), server.recv_text()).await;
    assert!(early.is_err(), "{early:?}");
    // Make room for the rest of the reply and half of the ping.
    let mut written = vec![0; PIPE_BYTES + 5];
    let (start, rest) = written.split_at_mut(2);
    peer.get_mut().read_exact(start).await.unwrap();
    held.store(false, Ordering::Relaxed);
    let early = timeout(Duration::from_secs(1), server.recv_text()).await;
    assert!(early.is_err(), "{early:?}");
    peer.send(keep_alive_ping()).await.unwrap();
    peer.send(keep_alive_ping()).await.unwrap();
    let early = timeout(Duration::from_secs(1), server.recv_text()).await;
    assert!(early.is_err(), "{early:?}");
    held.store(false, Ordering::Relaxed);

    let both = async {
        tokio::select! {
            received = server.recv_text() => panic!("{received:?}"),
            read = peer.get_mut().read_exact(rest) => read,
        }
    };

    timeout(HOUR, both).await.unwrap().unwrap();

    // The first reply, the ping and the latest reply follow the message.
    assert_eq!(written[PIPE_BYTES - 1..], [0x8a, 0, 0x89, 0, 0x8a, 0]);
}

#[tokio::test(start_paused = true)]
async fn receives_cancelled_over_and_over_keep_pings_and_messages_whole() {
    // The masked ping of a client is longer than the pipe.
    let (server, client) = duplex(4);
    let (mut server, client) = connect_both(server, client).await.unwrap();
    let mut client = client.keep_alive_timeout(Duration::from_millis(100));
    let note = sample_text("after-many-pings");
    let peer = async {
        let quiet = timeout(Duration::from_secs(2), server.recv_text()).await;
        assert!(quiet.is_err(), "{quiet:?}");
        server.send_text(&note).await.unwrap();

        server.recv_text().await
    };

    let cancelled = async {
        let received = loop {
            if let Ok(received) = timeout(Duration::from_millis(3), client.recv_text()).await {
                break received;
            }
        };

        assert_eq!(received.unwrap().as_ref(), Some(&note));
        client.send_text(&note).await.unwrap();
    };

    let both = async { tokio::join!(peer, cancelled) };
    let (echoed, ()) = timeout(HOUR, both).await.unwrap();

    assert_eq!(echoed.unwrap().as_ref(), Some(&note));
}

// A transport whose flush waits from a write that takes only part of its input until it is let
// go. Nothing wakes the task then.
struct Stalling {
    inner: DuplexStream,
    held: Arc<AtomicBool>,
}

impl AsyncRead for Stalling {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Stalling {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.inner).poll_write(cx, buf);
        if matches!(written, Poll::Ready(Ok(written)) if written < buf.len()) {
            self.held.store(true, Ordering::Relaxed);
        }

        written
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.held.load(Ordering::Relaxed) {
            return Poll::Pending;
        }

        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
