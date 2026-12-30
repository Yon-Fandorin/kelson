use std::{error::Error, io, time::Duration};

use futures_util::{SinkExt, StreamExt};
use kelson_websocket::{
    WebSocket, WebSocketError,
    tungstenite::{Error as TransportError, Message as Frame, protocol::Role},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, BufStream, DuplexStream, duplex},
    time::{Instant, sleep, timeout},
};
use tokio_tungstenite::WebSocketStream;

use super::support::{
    BUFFER_BYTES, HOUR, LIMIT, Sender, assert_after, connect_both, keep_alive_ping, send_as,
};
use crate::{
    gate::gated_connection,
    slow_link::slow_link,
    support::{PIPE_BYTES, connect, is_io_error, sample_text, upgrade},
};

// Two minutes at the 1 kB a second of the slow link, four times `LIMIT`.
const LARGE_BYTES: usize = 120_000;

#[tokio::test(start_paused = true)]
async fn a_large_message_that_moves_slowly_keeps_both_ends() {
    for sender in [Sender::Send, Sender::Split] {
        for from_server in [true, false] {
            let (server, client) = slow_link(None);
            let (server, client) = kept(connect_both(server, client).await.unwrap());
            let (from, to) = match from_server {
                true => (server, client),
                false => (client, server),
            };

            timeout(HOUR, assert_carries(from, to, sender))
                .await
                .unwrap()
                .unwrap_or_else(|error| panic!("{sender:?}: {error:?}"));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_transport_with_a_buffer_of_its_own_keeps_both_ends() {
    for sender in [Sender::Send, Sender::Split] {
        let (server, client) = slow_link(None);
        let server = BufStream::with_capacity(PIPE_BYTES, BUFFER_BYTES, server);
        let client = BufStream::with_capacity(PIPE_BYTES, BUFFER_BYTES, client);
        let (server, client) = kept(connect_both(server, client).await.unwrap());

        timeout(HOUR, assert_carries(client, server, sender))
            .await
            .unwrap()
            .unwrap_or_else(|error| panic!("{sender:?}: {error:?}"));
    }
}

#[tokio::test(start_paused = true)]
async fn a_link_that_dies_during_a_large_message_ends_both_sides_after_the_limit() {
    const ALIVE: Duration = Duration::from_secs(10);

    for sender in [Sender::Send, Sender::Split] {
        let started = Instant::now();
        let (server, client) = slow_link(Some(ALIVE));
        let (server, mut client) = kept(connect_both(server, client).await.unwrap());
        let large = "x".repeat(LARGE_BYTES);

        let send = async {
            let sent = send_as(server, &large, sender).await;

            (sent, started.elapsed())
        };

        let receive = async { (client.recv_text().await, started.elapsed()) };
        let both = async { tokio::join!(send, receive) };
        let ((sent, sent_at), (received, received_at)) = timeout(HOUR, both).await.unwrap();

        assert!(
            matches!(sent, Err(WebSocketError::TimedOut)),
            "{sender:?}: {sent:?}"
        );
        assert!(
            matches!(received, Err(WebSocketError::TimedOut)),
            "{sender:?}: {received:?}"
        );
        // The last bytes move just before the relay stalls, so both timers expire near ALIVE +
        // LIMIT.
        for at in [sent_at, received_at] {
            let end = ALIVE + LIMIT;
            assert!(
                (end - Duration::from_secs(1)..=end + Duration::from_secs(1)).contains(&at),
                "{sender:?}: {at:?}"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_send_that_waits_does_not_inherit_the_silence_before_it() {
    // Time from the last pong to the send, and from the send until the peer reads again.
    for quiet in [1, 11, 14].map(Duration::from_secs) {
        for unread in [16, 20, 25].map(Duration::from_secs) {
            for sender in [Sender::Send, Sender::Split] {
                let (server, peer) = connect().await.unwrap();
                assert_send_survives(server, peer, sender, quiet, unread)
                    .await
                    .unwrap();

                // This transport takes the message into its own buffer, and only the flush waits.
                let (server, client) = duplex(PIPE_BYTES);
                let server = BufStream::with_capacity(PIPE_BYTES, BUFFER_BYTES, server);
                let (server, peer) = upgrade(server, client).await.unwrap();
                assert_send_survives(server, peer, sender, quiet, unread)
                    .await
                    .unwrap();
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_send_that_the_peer_never_reads_ends_after_the_limit() {
    for sender in [Sender::Send, Sender::Split] {
        let (server, _peer) = connect().await.unwrap();
        let large = "x".repeat(2 * PIPE_BYTES);
        assert_send_times_out(server, sender, &large).await.unwrap();

        // The message does not fit in the buffer of this transport either.
        let (server, client) = duplex(PIPE_BYTES);
        let server = BufStream::with_capacity(PIPE_BYTES, BUFFER_BYTES, server);
        let (server, _peer) = upgrade(server, client).await.unwrap();
        let larger = "x".repeat(2 * BUFFER_BYTES);
        assert_send_times_out(server, sender, &larger)
            .await
            .unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_reset_after_a_paced_write_is_not_retried() {
    const PART: usize = 16 * 1024;
    let (server, _peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PART * 2)
            .await
            .unwrap();
    let mut server = server.keep_alive_timeout(LIMIT);
    let large = "x".repeat(PART + 1);
    // The first part includes the four-byte header, leaving five payload bytes to write.
    gate.borrow_mut().reset_write_len = Some(5);
    let sent = server.send_text(&large).await;
    assert!(
        matches!(&sent, Err(error) if is_io_error(error, io::ErrorKind::ConnectionReset)),
        "{sent:?}"
    );
}

fn kept<S, C>((server, client): (WebSocket<S>, WebSocket<C>)) -> (WebSocket<S>, WebSocket<C>)
where
    S: AsyncRead + AsyncWrite + Unpin,
    C: AsyncRead + AsyncWrite + Unpin,
{
    (
        server.keep_alive_timeout(LIMIT),
        client.keep_alive_timeout(LIMIT),
    )
}

// Sends a large message from `from` to `to` and a short reply back.
async fn assert_carries<F, T>(
    mut from: WebSocket<F>,
    mut to: WebSocket<T>,
    sender: Sender,
) -> Result<(), Box<dyn Error>>
where
    F: AsyncRead + AsyncWrite + Unpin,
    T: AsyncRead + AsyncWrite + Unpin,
{
    let large = "x".repeat(LARGE_BYTES);
    let reply = sample_text("received");
    let started = Instant::now();

    let send = async {
        match sender {
            Sender::Send => {
                from.send_text(&large).await?;

                from.recv_text().await
            },
            Sender::Split => {
                let (mut tx, mut rx) = from.split();
                let ((), reply) = tokio::try_join!(tx.send_text(&large), rx.recv_text())?;

                Ok::<_, WebSocketError>(reply)
            },
        }
    };

    let receive = async {
        let received = to.recv_text().await?;
        to.send_text(&reply).await?;

        Ok::<_, WebSocketError>(received)
    };

    let (answered, received) = tokio::join!(send, receive);

    assert_eq!(answered?, Some(reply), "{sender:?}");
    assert_eq!(received?.as_ref(), Some(&large), "{sender:?}");
    assert!(started.elapsed() > LIMIT * 3, "{:?}", started.elapsed());

    Ok(())
}

// The peer answers the ping of second 15. `quiet` later the server sends a message that the pipe
// cannot take, and the peer reads it `unread` after that.
async fn assert_send_survives<S: AsyncRead + AsyncWrite + Unpin>(
    server: WebSocket<S>,
    mut peer: WebSocketStream<DuplexStream>,
    sender: Sender,
    quiet: Duration,
    unread: Duration,
) -> Result<(), Box<dyn Error>> {
    let mut server = server.keep_alive_timeout(LIMIT);
    let answer = async {
        let frame = peer.next().await;
        peer.flush().await?;

        Ok::<_, TransportError>(frame)
    };

    let (early, answered) = tokio::join!(timeout(LIMIT / 2 + quiet, server.recv_text()), answer);
    assert!(early.is_err(), "{early:?}");
    assert_eq!(answered?.transpose()?, Some(keep_alive_ping()));
    let large = "x".repeat(2 * PIPE_BYTES);
    let read = async {
        sleep(unread).await;

        peer.next().await
    };

    let both = async { tokio::join!(send_as(server, &large, sender), read) };
    let (sent, frame) = timeout(HOUR, both).await?;

    assert!(sent.is_ok(), "{sender:?} {quiet:?} {unread:?}: {sent:?}");
    assert_eq!(frame.transpose()?, Some(Frame::text(large.clone())));

    Ok(())
}

// Sends `large` to a peer that reads nothing, a third of the limit after the connection opened.
async fn assert_send_times_out<S: AsyncRead + AsyncWrite + Unpin>(
    server: WebSocket<S>,
    sender: Sender,
    large: &str,
) -> Result<(), Box<dyn Error>> {
    let server = server.keep_alive_timeout(LIMIT);
    sleep(LIMIT / 3).await;
    let started = Instant::now();

    let sent = timeout(HOUR, send_as(server, large, sender)).await?;

    assert!(
        matches!(sent, Err(WebSocketError::TimedOut)),
        "{sender:?}: {sent:?}"
    );
    assert_after(started.elapsed(), LIMIT);

    Ok(())
}
