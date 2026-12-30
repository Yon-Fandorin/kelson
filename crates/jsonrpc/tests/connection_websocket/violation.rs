//! Tests how the driver ends a connection after a protocol violation.

use std::time::Duration;

use futures_util::StreamExt;
use kelson_jsonrpc::{
    CodecError, Connection, ConnectionError,
    error::{CodedError, Kind},
    websocket::{
        Connector, WebSocketError,
        tungstenite::{
            Message as Frame,
            protocol::{CloseFrame, frame::coding::CloseCode},
        },
    },
};
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, duplex},
    time::timeout,
};
use tokio_tungstenite::accept_async;

use super::support::raw_pair;

#[tokio::test]
async fn a_malformed_message_fails_waiting_and_later_calls() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;
        // This unmasked text frame, as a server sends it, holds no JSON.
        server.write_all(b"\x81\x03bad").await.unwrap();

        for attempt in ["waiting", "later"] {
            let result = client.call::<Value>("read", ()).await;
            assert!(
                matches!(
                    result,
                    Err(ConnectionError::Decode(CodecError::InvalidJson))
                ),
                "{attempt}: {result:?}"
            );
            let error = result.unwrap_err();
            assert_eq!(error.kind(), Kind::Internal, "{attempt}");
            assert!(!error.is_transient(), "{attempt}: {error:?}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_driver_sends_close_codes_for_websocket_violations() {
    timeout(Duration::from_secs(5), async {
        let connector = Connector::default().max_message_size(1);
        for (input, code) in [
            // A server must not mask its frames.
            (&b"\x81\x80\0\0\0\0"[..], CloseCode::Protocol),
            (&b"\x81\x01\xff"[..], CloseCode::Invalid),
            (&b"\x81\x02{}"[..], CloseCode::Size),
        ] {
            let (a, b) = duplex(1024);
            let (socket, server) = tokio::join!(
                connector.clone().connect_stream(a, "ws://localhost/"),
                accept_async(b)
            );
            let client = Connection::from_websocket(socket.unwrap()).unwrap();
            let mut server = server.unwrap();
            server.get_mut().write_all(input).await.unwrap();
            let error = client.recv().await.unwrap_err();
            let expected = match &error {
                ConnectionError::MessageTooLarge => code == CloseCode::Size,
                ConnectionError::WebSocket(WebSocketError::Protocol(_)) => {
                    code == CloseCode::Protocol
                },
                ConnectionError::WebSocket(WebSocketError::InvalidUtf8) => {
                    code == CloseCode::Invalid
                },
                _ => false,
            };
            assert!(expected, "{error:?}");
            let close = CloseFrame {
                code,
                reason: Default::default(),
            };
            assert_eq!(
                server.next().await.unwrap().unwrap(),
                Frame::Close(Some(close))
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_driver_drops_the_stream_without_a_close_on_binary_or_codec_errors() {
    timeout(Duration::from_secs(5), async {
        for input in [b"\x82\x02{}", b"\x81\x02{}"] {
            let (client, mut server) = raw_pair(1024).await;
            server.write_all(input).await.unwrap();
            let error = client.recv().await.unwrap_err();
            assert!(
                matches!(
                    (input[0], &error),
                    (0x82, ConnectionError::WebSocket(WebSocketError::Binary))
                        | (0x81, ConnectionError::Decode(CodecError::InvalidMessage))
                ),
                "{error:?}"
            );
            let mut output = Vec::new();
            server.read_to_end(&mut output).await.unwrap();
            assert!(output.is_empty(), "{output:?}");
        }
    })
    .await
    .unwrap();
}
