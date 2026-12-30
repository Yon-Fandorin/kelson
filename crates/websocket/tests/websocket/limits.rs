use std::pin::pin;

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    MAX_MESSAGE_SIZE, WebSocket, WebSocketError,
    tungstenite::{
        Message as Frame,
        protocol::{
            Role,
            frame::{
                Frame as Fragment,
                coding::{CloseCode, Data, OpCode},
            },
        },
    },
};
use tokio::{
    io::{AsyncWriteExt, duplex},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{accept_async, client_async};

use super::{
    gate::{gated_connection, release_writes},
    support::{
        ALLOWED, PIPE_BYTES, ROOMY_PIPE_BYTES, TIMEOUT, URL, close_frame, connect, pair,
        poll_bounded, sample_text, upgrade_with_limit,
    },
};

#[tokio::test]
async fn size_limit_applies_to_assembled_messages() {
    timeout(TIMEOUT, async {
        let (mut server, mut client) = connect().await.unwrap();
        let mut text = b"ready".to_vec();
        text.resize(MAX_MESSAGE_SIZE, b' ');
        let (sent, received) = tokio::join!(
            client.send(Frame::text(String::from_utf8(text).unwrap())),
            server.recv_text(),
        );
        sent.unwrap();
        assert!(matches!(
            received.unwrap(),
            Some(ref text) if text.len() == MAX_MESSAGE_SIZE
        ));

        let first = Fragment::message(
            vec![b' '; MAX_MESSAGE_SIZE],
            OpCode::Data(Data::Text),
            false,
        );
        let last = Fragment::message(vec![b' '], OpCode::Data(Data::Continue), true);
        let send = async {
            client.send(Frame::Frame(first)).await.unwrap();
            client.send(Frame::Frame(last)).await.unwrap();
        };

        let ((), received) = tokio::join!(send, server.recv_text());
        assert!(
            matches!(&received, Err(WebSocketError::MessageTooLarge)),
            "expected the fragments to exceed the size limit, got {received:?}"
        );
        assert!(matches!(
            server.recv_text().await,
            Err(WebSocketError::Closed)
        ));
        assert_eq!(
            client.next().await.unwrap().unwrap(),
            close_frame(CloseCode::Size, "")
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn an_oversized_frame_on_tcp_gets_a_close_code() {
    timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (client, server) = tokio::join!(
            TcpStream::connect(listener.local_addr().unwrap()),
            listener.accept()
        );
        let limit = 64;
        let (accepted, connected) = tokio::join!(
            WebSocket::accept_with_limit(server.unwrap().0, &[], limit),
            client_async(URL, client.unwrap()),
        );
        let mut server = accepted.unwrap();
        let (mut client, _) = connected.unwrap();
        // Send only the header, one byte over the smallest frame limit. Input left unread could
        // reset the connection, and then the operating system decides whether the peer still sees
        // the code.
        let header = text_header(126);
        client.get_mut().write_all(&header).await.unwrap();
        let received = server.recv_text().await;
        assert!(
            matches!(received, Err(WebSocketError::MessageTooLarge)),
            "{received:?}"
        );
        assert_eq!(
            client.next().await.unwrap().unwrap(),
            close_frame(CloseCode::Size, "")
        );
    })
    .await
    .unwrap();
}

// Returns the header of a masked text frame that announces `length` payload bytes.
fn text_header(length: u64) -> Vec<u8> {
    let mut header = vec![0x81, 0xff];
    header.extend(length.to_be_bytes());
    header.extend([1, 2, 3, 4]);

    header
}

#[tokio::test]
async fn an_oversized_frame_length_is_rejected_from_its_header() {
    timeout(TIMEOUT, async {
        let over_default = u64::try_from(MAX_MESSAGE_SIZE).unwrap() + 1;
        // The second length is zero after narrowing to a 32-bit word.
        for length in [over_default, 1 << 32] {
            let (mut server, mut client) = connect().await.unwrap();
            let header = text_header(length);
            client.get_mut().write_all(&header).await.unwrap();

            let received = server.recv_text().await;
            assert!(
                matches!(&received, Err(WebSocketError::MessageTooLarge)),
                "{length}: {received:?}"
            );
            assert!(
                matches!(server.recv_text().await, Err(WebSocketError::Closed)),
                "{length}"
            );
        }

        // A raised limit waits for the payload of a frame over the default.
        let limit = MAX_MESSAGE_SIZE * 2;
        let (server, client) = duplex(PIPE_BYTES);
        let (mut server, mut client) = upgrade_with_limit(server, client, limit).await.unwrap();
        let header = text_header(over_default);
        client.get_mut().write_all(&header).await.unwrap();
        let received = poll_bounded(pin!(server.recv_text())).await;
        assert!(received.is_none(), "{received:?}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn connections_report_the_limit_they_were_given() {
    timeout(TIMEOUT, async {
        for limit in [0, 64] {
            let (server, client) = pair(ROOMY_PIPE_BYTES, limit).await.unwrap();
            assert_eq!(server.message_limit(), limit, "{limit}");
            assert_eq!(client.message_limit(), limit, "{limit}");
        }

        let (server, client) = pair(ROOMY_PIPE_BYTES, usize::MAX).await.unwrap();
        let ceiling = isize::MAX as usize - 128 * 1024;
        assert_eq!(server.message_limit(), ceiling);
        assert_eq!(client.message_limit(), ceiling);

        // Connections made without a limit use the default one.
        let (server, client) = duplex(PIPE_BYTES);
        let (accepted, connected) = tokio::join!(
            WebSocket::accept(server, &ALLOWED),
            kelson_websocket::Connector::default().connect_stream(client, URL),
        );
        assert_eq!(accepted.unwrap().message_limit(), MAX_MESSAGE_SIZE);
        assert_eq!(connected.unwrap().message_limit(), MAX_MESSAGE_SIZE);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_message_of_exactly_the_limit_is_sent_and_a_longer_one_is_refused() {
    timeout(TIMEOUT, async {
        let note = sample_text("ready");
        let limit = note.len();
        let (mut server, mut client) = pair(ROOMY_PIPE_BYTES, limit).await.unwrap();
        let (sent, received) = tokio::join!(client.send_text(&note), server.recv_text());
        sent.unwrap();
        assert_eq!(received.unwrap(), Some(note.clone()));

        // An outgoing message over the limit fails before I/O.
        assert!(matches!(
            client.send_text(sample_text("ready!")).await,
            Err(WebSocketError::SendTooLarge)
        ));
        let (sent, received) = tokio::join!(client.send_text(&note), server.recv_text());
        sent.unwrap();
        assert_eq!(received.unwrap(), Some(note));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_small_limit_still_allows_full_control_frames() {
    timeout(TIMEOUT, async {
        let limit = 64;
        let (server, client) = duplex(PIPE_BYTES);
        let (mut server, mut client) = upgrade_with_limit(server, client, limit).await.unwrap();

        client
            .send(Frame::Ping(vec![b'p'; 125].into()))
            .await
            .unwrap();
        client.send(Frame::text("ready")).await.unwrap();
        assert!(matches!(
            server.recv_text().await.unwrap(),
            Some(ref text) if text == "ready"
        ));
        let Some(Ok(Frame::Pong(payload))) = client.next().await else {
            panic!("expected a pong");
        };

        assert_eq!(payload.len(), 125);

        let (sent, received) =
            tokio::join!(client.send(Frame::text(" ".repeat(65))), server.recv_text(),);
        sent.unwrap();
        assert!(
            matches!(&received, Err(WebSocketError::MessageTooLarge)),
            "{received:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_client_refuses_a_message_over_its_limit() {
    timeout(TIMEOUT, async {
        let limit = 64;
        let (server, client) = duplex(PIPE_BYTES);
        let (connected, accepted) = tokio::join!(
            kelson_websocket::Connector::default()
                .max_message_size(limit)
                .connect_stream(client, URL),
            accept_async(server),
        );
        let mut client = connected.unwrap();
        let mut server = accepted.unwrap();

        server.send(Frame::text(" ".repeat(65))).await.unwrap();
        let received = client.recv_text().await;
        assert!(
            matches!(&received, Err(WebSocketError::MessageTooLarge)),
            "{received:?}"
        );
        assert!(matches!(
            client.recv_text().await,
            Err(WebSocketError::Closed)
        ));
        assert_eq!(
            server.next().await.unwrap().unwrap(),
            close_frame(CloseCode::Size, "")
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_raised_limit_carries_a_message_of_exactly_that_size() {
    timeout(TIMEOUT, async {
        let large = "x".repeat(MAX_MESSAGE_SIZE + 1);
        let limit = large.len();
        let (mut server, mut client) = pair(ROOMY_PIPE_BYTES, limit).await.unwrap();

        let (sent, received) = tokio::join!(client.send_text(&large), server.recv_text());
        sent.unwrap();
        assert_eq!(received.unwrap(), Some(large));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_raised_limit_applies_to_messages_read_during_a_send() {
    timeout(TIMEOUT, async {
        let large = "x".repeat(MAX_MESSAGE_SIZE + 1);
        let limit = MAX_MESSAGE_SIZE * 2;
        // The pipe holds the whole incoming message while the send is blocked.
        let (socket, mut peer, gate) = gated_connection(Role::Server, limit, limit).await.unwrap();
        let outgoing = sample_text("ready");
        let (mut tx, mut rx) = socket.split();

        gate.borrow_mut().blocked = true;
        {
            let mut send = pin!(tx.send_text(&outgoing));
            assert!(poll!(send.as_mut()).is_pending());
            let text = large.clone();
            peer.send(Frame::text(text)).await.unwrap();
            assert_eq!(rx.recv_text().await.unwrap(), Some(large));
            let sent = poll_bounded(send.as_mut()).await;
            assert!(sent.is_none(), "{sent:?}");
            release_writes(&gate).unwrap();
            send.await.unwrap();
        }

        assert_eq!(
            peer.next().await.unwrap().unwrap(),
            Frame::text(outgoing.clone())
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_split_sender_accepts_the_limit_after_rejecting_one_byte_more() {
    timeout(TIMEOUT, async {
        let note = sample_text("ready");
        let (mut server, client) = pair(ROOMY_PIPE_BYTES, note.len()).await.unwrap();
        let (mut tx, _rx) = client.split();

        assert!(matches!(
            tx.send_text(sample_text("ready!")).await,
            Err(WebSocketError::SendTooLarge)
        ));
        tx.send_text(&note).await.unwrap();
        assert_eq!(server.recv_text().await.unwrap(), Some(note));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn zero_allows_only_empty_text_in_both_directions() {
    let (server, client) = duplex(PIPE_BYTES);
    let (mut socket, mut peer) = upgrade_with_limit(server, client, 0).await.unwrap();
    assert!(matches!(
        socket.send_text("x").await,
        Err(WebSocketError::SendTooLarge)
    ));
    socket.send_text("").await.unwrap();
    assert_eq!(peer.next().await.unwrap().unwrap(), Frame::text(""));

    peer.send(Frame::text("")).await.unwrap();
    assert_eq!(socket.recv_text().await.unwrap().as_deref(), Some(""));
    peer.send(Frame::text("x")).await.unwrap();
    assert!(matches!(
        socket.recv_text().await,
        Err(WebSocketError::MessageTooLarge)
    ));
}
