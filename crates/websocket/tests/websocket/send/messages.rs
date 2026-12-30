use std::{
    io,
    pin::pin,
    task::{Context, Waker},
};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{Message as Frame, protocol::Role},
};
use tokio::time::timeout;

use crate::{
    gate::{gated_connection, release_writes},
    support::{
        PIPE_BYTES, TIMEOUT, assert_receives, connect, is_io_error, message_at_small_limit, pair,
        sample_text,
    },
};

#[tokio::test]
async fn cancelling_a_blocked_send_closes_the_connection() {
    timeout(TIMEOUT, async {
        let (mut server, _client) = connect().await.unwrap();
        let large = "x".repeat(2 * PIPE_BYTES);
        let mut context = Context::from_waker(Waker::noop());
        assert!(
            pin!(server.send_text(&large))
                .poll(&mut context)
                .is_pending()
        );
        assert!(matches!(
            server.send_text(&large).await,
            Err(WebSocketError::Closed)
        ));
        assert!(matches!(
            server.recv_text().await,
            Err(WebSocketError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn stopping_the_receive_loop_cancels_an_active_send() {
    timeout(TIMEOUT, async {
        let (server, mut peer) = connect().await.unwrap();
        let (mut tx, mut rx) = server.split();
        let large = "x".repeat(2 * PIPE_BYTES);
        let stop = sample_text("stop");
        peer.send(Frame::text(stop.clone())).await.unwrap();

        // The application stops both loops when routing the incoming message fails.
        let route = async {
            assert_eq!(rx.recv_text().await.unwrap(), Some(stop));

            Err::<(), _>("routing stopped")
        };

        let result = tokio::select! {
            biased;
            sent = tx.send_text(&large) => panic!("unexpected send result {sent:?}"),
            result = route => result,
        };
        assert_eq!(result, Err("routing stopped"));
        assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
        assert!(matches!(
            tx.send_text(&large).await,
            Err(WebSocketError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_binary_message_during_a_send_leaves_both_directions_usable() {
    timeout(TIMEOUT, async {
        let (message, limit) = message_at_small_limit();
        let (socket, mut peer, gate) = gated_connection(Role::Server, limit, PIPE_BYTES)
            .await
            .unwrap();
        let (mut tx, mut rx) = socket.split();
        gate.borrow_mut().blocked = true;
        let mut send = pin!(tx.send_text(&message));
        assert!(poll!(send.as_mut()).is_pending());

        peer.send(Frame::binary(b"{}".to_vec())).await.unwrap();
        assert!(matches!(rx.recv_text().await, Err(WebSocketError::Binary)));
        peer.send(Frame::text(message.clone())).await.unwrap();
        assert_eq!(rx.recv_text().await.unwrap(), Some(message.clone()));

        release_writes(&gate).unwrap();
        send.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failed_send_closes_the_connection() {
    timeout(TIMEOUT, async {
        let (mut socket, _peer, gate) =
            gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                .await
                .unwrap();
        {
            let mut state = gate.borrow_mut();
            state.reset_next_write = true;
            state.recorded_writes = Some(Vec::new());
        }

        let message = sample_text("lost");

        let sent = socket.send_text(&message).await;
        assert!(
            matches!(&sent, Err(error) if is_io_error(error, io::ErrorKind::ConnectionReset)),
            "{sent:?}"
        );
        assert!(matches!(
            socket.send_text(&message).await,
            Err(WebSocketError::Closed)
        ));
        assert!(matches!(
            socket.recv_text().await,
            Err(WebSocketError::Closed)
        ));
        let attempts = gate.borrow().recorded_writes.as_ref().map(Vec::len);
        assert_eq!(attempts, Some(1));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_plain_send_leaves_incoming_messages_for_recv() {
    timeout(TIMEOUT, async {
        let (mut server, mut client) = connect().await.unwrap();
        let note = sample_text("note");
        client.send(Frame::text(note.clone())).await.unwrap();
        // The send blocks until the peer reads, with the note already waiting.
        let large = "x".repeat(2 * PIPE_BYTES);

        let (sent, frame) = tokio::join!(server.send_text(&large), client.next());

        sent.unwrap();
        assert_eq!(frame.unwrap().unwrap(), Frame::text(large.clone()));
        assert_receives(&mut server, &note).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn simultaneous_duplex_sends_deliver_both_messages() {
    timeout(TIMEOUT, async {
        let (server, client) = pair(1024, kelson_websocket::MAX_MESSAGE_SIZE)
            .await
            .unwrap();
        let (mut server_tx, mut server_rx) = server.split();
        let (mut client_tx, mut client_rx) = client.split();
        let from_server = "x".repeat(1 << 20);
        let from_client = "x".repeat((1 << 20) + 1);
        let outgoing_client = from_client.clone();
        let outgoing = from_server.clone();
        let send_server = tokio::spawn(async move {
            server_tx.send_text(&outgoing).await.unwrap();

            server_tx
        });
        let send_client = tokio::spawn(async move {
            client_tx.send_text(outgoing_client).await.unwrap();

            client_tx
        });
        let read_server = tokio::spawn(async move {
            let received = server_rx.recv_text().await.unwrap();

            (server_rx, received)
        });
        let read_client = tokio::spawn(async move {
            let received = client_rx.recv_text().await.unwrap();

            (client_rx, received)
        });
        let mut server_tx = send_server.await.unwrap();
        let mut client_tx = send_client.await.unwrap();
        let (mut server_rx, received) = read_server.await.unwrap();
        assert_eq!(received, Some(from_client));
        let (mut client_rx, received) = read_client.await.unwrap();
        assert_eq!(received, Some(from_server));

        let server_note = sample_text("server_ready");
        let client_note = sample_text("client_ready");
        server_tx.send_text(&server_note).await.unwrap();
        client_tx.send_text(&client_note).await.unwrap();
        assert_eq!(server_rx.recv_text().await.unwrap(), Some(client_note));
        assert_eq!(client_rx.recv_text().await.unwrap(), Some(server_note));
    })
    .await
    .unwrap();
}

#[cfg(feature = "json")]
#[tokio::test]
async fn serialization_stops_at_the_limit_and_leaves_the_socket_usable() {
    use std::{cell::Cell, error::Error as _};

    use kelson_websocket::serde::{
        Serialize, Serializer,
        ser::{Error, SerializeSeq},
    };

    struct Counted(Cell<usize>);

    impl Serialize for Counted {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut seq = serializer.serialize_seq(None)?;
            for n in 0..10 {
                self.0.set(n + 1);
                seq.serialize_element(&n)?;
            }

            seq.end()
        }
    }

    struct Rejected;

    impl Serialize for Rejected {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(S::Error::custom("private login"))
        }
    }

    let (mut socket, mut peer) = pair(PIPE_BYTES, 5).await.unwrap();
    let counted = Counted(Cell::new(0));
    assert!(matches!(
        socket.send_json(&counted).await,
        Err(WebSocketError::SendTooLarge)
    ));
    assert_eq!(counted.0.get(), 3);
    let error = socket.send_json(&Rejected).await.unwrap_err();
    assert!(matches!(error, WebSocketError::Encode));
    assert!(!format!("{error:?} {error}").contains("private"));
    assert!(error.source().is_none());

    socket.send_json("가").await.unwrap();
    assert_eq!(peer.recv_text().await.unwrap().as_deref(), Some("\"가\""));
    let (mut tx, _) = socket.split();
    assert!(matches!(
        tx.send_json("가!").await,
        Err(WebSocketError::SendTooLarge)
    ));
    assert!(matches!(
        tx.send_json(&Rejected).await,
        Err(WebSocketError::Encode)
    ));
    tx.send_json(&true).await.unwrap();
    assert_eq!(peer.recv_json::<bool>().await.unwrap(), Some(true));
}
