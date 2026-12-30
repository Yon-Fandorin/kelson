//! Tests local shutdown, peer close frames, broken connections and failed writes.

use std::{io::ErrorKind, time::Duration};

use futures_util::{SinkExt, StreamExt};
use kelson_jsonrpc::{
    Connection, ConnectionError,
    error::{CodedError, Kind},
    extension,
    websocket::{
        WebSocketError,
        tungstenite::{
            Message as Frame,
            protocol::{CloseFrame, Role, frame::coding::CloseCode},
        },
    },
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use tokio_tungstenite::{WebSocketStream, accept_async};

use super::support::{accept, connect, raw_pair, read_request, subscribed_pair};

#[tokio::test]
async fn a_close_from_the_server_is_answered_with_its_code() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());
        let accept = async { accept_async(listener.accept().await.unwrap().0).await };
        let (client, server) = tokio::join!(connect(&url), accept);
        let (client, mut server) = (client.unwrap(), server.unwrap());

        let close = CloseFrame {
            code: CloseCode::Policy,
            reason: "access denied".into(),
        };
        server.close(Some(close.clone())).await.unwrap();
        let reply = server.next().await.unwrap().unwrap();
        assert_eq!(reply, Frame::Close(Some(close)));

        let end = client.on_disconnect().await;
        assert_eq!(end.peer_close_code(), Some(1008));
        assert!(matches!(end.error(), ConnectionError::Closed));
        assert!(end.error().is_transient());
        assert!(matches!(client.recv().await, Err(ConnectionError::Closed)));
        assert!(matches!(
            client.close_with(1000, "done").await,
            Err(ConnectionError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dropping_a_subscription_closes_locally_without_a_peer_code() {
    timeout(Duration::from_secs(5), async {
        let (client, subscription, _server) = subscribed_pair().await;
        drop(subscription);

        let end = client.on_disconnect().await;
        assert!(matches!(end.error(), ConnectionError::Closed));
        assert_eq!(end.peer_close_code(), None);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn shutdown_releases_the_socket_without_a_close_handshake() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;
        client.shutdown().await.unwrap();
        let mut output = Vec::new();
        server.read_to_end(&mut output).await.unwrap();
        assert!(output.is_empty(), "{output:?}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_subscription_receives_its_events_before_the_write_error() {
    timeout(Duration::from_secs(5), async {
        let (client, mut subscription, server) = subscribed_pair().await;
        let mut peer = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        for n in [1, 2] {
            let event = json!({"jsonrpc":"2.0","method":extension::EVENT,"params":{"n":n}});
            peer.send(Frame::text(event.to_string())).await.unwrap();
        }

        drop(peer);
        let sent = client.notify(&json!({"method":"late"})).await;
        assert!(
            matches!(sent, Err(ConnectionError::WebSocket(_))),
            "{sent:?}"
        );
        for n in [1, 2] {
            assert_eq!(subscription.recv().await.unwrap(), json!({"n":n}));
        }

        let Err(ConnectionError::WebSocket(error)) = subscription.recv().await else {
            panic!("expected the write error");
        };

        assert!(matches!(
            &error, WebSocketError::Io(io) if io.kind() == ErrorKind::BrokenPipe
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_peer_close_during_a_send_reports_closed() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;

        let close = async {
            // The first byte shows that the call is being sent.
            server.read_u8().await.unwrap();
            // An unmasked close frame with status 1000, as a server sends it.
            server.write_all(b"\x88\x02\x03\xe8").await.unwrap();
            let mut rest = Vec::new();
            server.read_to_end(&mut rest).await.unwrap();
        };

        let large = json!(["x".repeat(65536)]);
        let (result, ()) = tokio::join!(client.call::<Value>("upload", large), close);

        assert!(matches!(result, Err(ConnectionError::Closed)), "{result:?}");
        assert_eq!(client.on_disconnect().await.peer_close_code(), Some(1000));
        let later = client.recv().await;
        assert!(matches!(later, Err(ConnectionError::Closed)), "{later:?}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failed_send_keeps_the_peer_close_code() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;
        let upload = json!({"method": "upload", "params": ["x".repeat(65536)]});
        let close = async move {
            // The send cannot finish in this pipe. Leave the rest of it unread.
            server.read_u8().await.unwrap();
            // The server closes with 1008 and drops the pipe before the next driver poll.
            server.write_all(b"\x88\x02\x03\xf0").await.unwrap();
        };

        let (sent, ()) = tokio::join!(client.notify(&upload), close);
        assert!(sent.is_err());
        assert_broken_pipe_with_policy_close(&client).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failed_pong_keeps_the_peer_close_code() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;
        // Queue an empty ping and a close with 1008 together, then refuse the pong.
        server.write_all(b"\x89\x00\x88\x02\x03\xf0").await.unwrap();
        drop(server);

        assert_broken_pipe_with_policy_close(&client).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_lost_connection_during_a_send_reports_a_transport_error() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;

        let disconnect = async move {
            // The first byte shows that the call is being sent.
            server.read_u8().await.unwrap();
            drop(server);
        };

        let large = json!(["x".repeat(65536)]);
        let (result, ()) = tokio::join!(client.call::<Value>("upload", large), disconnect);

        for result in [result.map(drop), client.recv().await.map(drop)] {
            assert!(
                matches!(
                    &result,
                    Err(ConnectionError::WebSocket(
                        WebSocketError::Io(_) | WebSocketError::Protocol(_)
                    ))
                ),
                "{result:?}"
            );
            let error = result.unwrap_err();
            assert_eq!(error.kind(), Kind::Unavailable);
            assert!(error.is_transient(), "{error:?}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_server_that_goes_away_is_unavailable() {
    // Windows takes about two seconds to report a refused connection.
    timeout(Duration::from_secs(20), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());

        assert_interrupted_upgrade(&listener, &url).await;

        // The server drops the upgraded connection with no close frame.
        let (client, server) = tokio::join!(connect(&url), accept(&listener, &[]));
        drop(server.unwrap());
        let error = client.unwrap().recv().await.unwrap_err();
        assert_eq!(error.kind(), Kind::Unavailable, "{error:?}");
        assert!(error.is_transient(), "{error:?}");

        assert_refused_connection(listener, url).await;
    })
    .await
    .unwrap();
}

async fn assert_interrupted_upgrade(listener: &TcpListener, url: &str) {
    // The server closes the connection with no answer to the upgrade.
    let hang_up = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        // Unread input would reset the connection instead of closing it.
        read_request(&mut stream).await;
    };

    let (result, ()) = tokio::join!(connect(url), hang_up);
    let error = result.unwrap_err();
    assert_eq!(error.kind(), Kind::Unavailable, "{error:?}");
    assert!(error.is_transient(), "{error:?}");
}

async fn assert_refused_connection(listener: TcpListener, url: String) {
    // Nothing listens any more.
    drop(listener);
    let error = connect(&url).await.unwrap_err();
    assert!(
        matches!(
            error,
            ConnectionError::WebSocket(WebSocketError::Connect(_))
        ),
        "{error:?}"
    );
    assert_eq!(error.kind(), Kind::Unavailable, "{error:?}");
    assert!(error.is_transient(), "{error:?}");
}

async fn assert_broken_pipe_with_policy_close(client: &Connection) {
    let end = client.on_disconnect().await;
    let ConnectionError::WebSocket(error) = end.error() else {
        panic!("expected a WebSocket write failure, got {end:?}");
    };

    assert!(matches!(
        &error, WebSocketError::Io(io) if io.kind() == ErrorKind::BrokenPipe
    ));
    assert_eq!(end.peer_close_code(), Some(1008));
}
