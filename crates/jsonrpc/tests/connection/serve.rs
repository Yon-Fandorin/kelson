//! Tests how the client serves peer requests and notifications while handling its own calls.

use kelson_jsonrpc::{
    Connection, ConnectionError, Id, Incoming, JsonRpcError, Message, MessageLimit, NdjsonWriter,
    ProtocolError,
};
use serde_json::{Value, json};
use tokio::{sync::mpsc::unbounded_channel, time::timeout};

use super::support::{LIMIT, pair, pair_with, raw, request, succeed};

#[tokio::test]
async fn reversed_responses_and_peer_requests_share_id_space_safely() {
    timeout(LIMIT, async {
        let (client, mut reader, mut writer) = pair(1);
        let peer = async {
            let first = request(&mut reader).await;
            let second = request(&mut reader).await;
            assert_ne!(first.0, second.0);

            let note = Message::Notification {
                method: "ready".into(),
                params: None,
            };
            let approval = Message::Request {
                id: first.0.clone(),
                method: "approve".into(),
                params: None,
            };
            writer.send(&note).await.unwrap();
            writer.send(&approval).await.unwrap();

            let reply = Message::Success {
                id: first.0.clone(),
                result: raw(json!(true)),
            };
            assert_eq!(reader.recv().await.unwrap(), Some(reply));

            for (id, method) in [second, first] {
                succeed(&mut writer, id, json!(method)).await;
            }
        };
        let calls = async {
            let (a, b) = tokio::join!(
                client.call::<Value>("a", ()),
                client.call::<Value>("b", json!([]))
            );
            assert_eq!(a.unwrap(), "a");
            assert_eq!(b.unwrap(), "b");
        };
        let run = async {
            let handler =
                client.serve(|message| async move { Ok(json!(split(message).0 == "approve")) });

            tokio::select! {
                result = handler => panic!("{result:?}"),
                () = calls => {},
            }
        };

        tokio::join!(peer, run);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn serve_hands_parameters_to_the_handler_and_replies_with_its_outcome() {
    timeout(LIMIT, async {
        let (client, mut reader, mut writer) = pair(1024);
        let (record, mut calls) = unbounded_channel();
        let handler = move |message: Incoming| {
            let record = record.clone();

            async move {
                let (method, params) = split(message);
                // Recording inside the future also catches a handler that is never awaited.
                record.send((method.clone(), params.clone())).unwrap();

                match method.as_str() {
                    "echo" => Ok(params.unwrap_or_default()),
                    _ => Err(ProtocolError::MethodNotFound.into()),
                }
            }
        };

        let peer = async {
            // The handler refuses the notification, which must not end the loop.
            let note = Message::Notification {
                method: "note".into(),
                params: Some(raw(json!([7]))),
            };
            writer.send(&note).await.unwrap();

            let id = Id::String("accepted".into());
            let accepted = Message::Request {
                id: id.clone(),
                method: "echo".into(),
                params: Some(raw(json!([1]))),
            };
            writer.send(&accepted).await.unwrap();
            let reply = Message::Success {
                id,
                result: raw(json!([1])),
            };
            assert_eq!(reader.recv().await.unwrap(), Some(reply));

            let id = Id::String("refused".into());
            let refused = Message::Request {
                id: id.clone(),
                method: "missing".into(),
                params: None,
            };
            writer.send(&refused).await.unwrap();
            let reply = Message::Failure {
                id,
                error: ProtocolError::MethodNotFound.into(),
            };
            assert_eq!(reader.recv().await.unwrap(), Some(reply));

            drop(writer);
        };
        let (result, ()) = tokio::join!(client.serve(handler), peer);
        assert!(matches!(result, Err(ConnectionError::Closed)), "{result:?}");

        for expected in [
            ("note", Some(json!([7]))),
            ("echo", Some(json!([1]))),
            ("missing", None),
        ] {
            let (method, params) = calls.try_recv().unwrap();
            assert_eq!((method.as_str(), params), expected);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn serve_answers_a_reply_it_cannot_send_with_an_internal_error() {
    timeout(LIMIT, async {
        let limit = MessageLimit::new(1024).unwrap();
        let builder = Connection::builder().max_message_size(limit);
        let (client, mut reader, tx) = pair_with(builder, 4096);
        let mut writer = NdjsonWriter::new(tx);
        let handler = |message: Incoming| async move {
            let (method, _) = split(message);
            let secret = "secret".repeat(200);
            // The envelope adds the level that goes over the 127 that a message can have.
            let deep = (1..127).fold(json!(["secret"]), |inner, _| json!([inner]));

            match method.as_str() {
                "large" => Ok(json!(secret)),
                "deep" => Ok(deep),
                "failure" => Err(JsonRpcError {
                    code: 1,
                    message: secret,
                    data: None,
                }),
                _ => Ok(json!(method)),
            }
        };
        let peer = async {
            for method in ["large", "deep", "failure"] {
                writer
                    .send(&Message::Request {
                        id: Id::String(method.into()),
                        method: method.into(),
                        params: None,
                    })
                    .await
                    .unwrap();

                // Exact equality shows that nothing of the reply reaches the peer.
                let expected = Message::Failure {
                    id: Id::String(method.into()),
                    error: ProtocolError::InternalError.into(),
                };
                assert_eq!(reader.recv().await.unwrap(), Some(expected), "{method}");
            }

            writer
                .send(&Message::Request {
                    id: Id::Number(1.into()),
                    method: "next".into(),
                    params: None,
                })
                .await
                .unwrap();
            let expected = Message::Success {
                id: Id::Number(1.into()),
                result: raw(json!("next")),
            };
            assert_eq!(reader.recv().await.unwrap(), Some(expected));
        };

        tokio::select! {
            result = client.serve(handler) => panic!("the loop stopped: {result:?}"),
            () = peer => {},
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn serve_leaves_a_request_unanswered_if_no_reply_to_it_fits() {
    timeout(LIMIT, async {
        let limit = MessageLimit::new(256).unwrap();
        let builder = Connection::builder().max_message_size(limit);
        let (client, mut reader, tx) = pair_with(builder, 4096);
        let mut writer = NdjsonWriter::new(tx);
        let peer = async {
            // The first request fits the limit. Its reply does not, and neither does an error
            // that repeats its ID.
            for (id, method) in [
                (Id::String("x".repeat(200)), "large"),
                (Id::Number(1.into()), "small"),
            ] {
                writer
                    .send(&Message::Request {
                        id,
                        method: method.into(),
                        params: None,
                    })
                    .await
                    .unwrap();
            }

            let expected = Message::Success {
                id: Id::Number(1.into()),
                result: raw(json!(true)),
            };
            assert_eq!(reader.recv().await.unwrap(), Some(expected));
        };

        let handler = |message: Incoming| async move {
            match split(message).0.as_str() {
                "large" => Ok(json!("x".repeat(300))),
                _ => Ok(json!(true)),
            }
        };

        tokio::select! {
            result = client.serve(handler) => panic!("the loop stopped: {result:?}"),
            () = peer => {},
        }
    })
    .await
    .unwrap();
}

// Returns the method and parsed params of a message that `serve` hands to its handler.
fn split(message: Incoming) -> (String, Option<Value>) {
    let (Incoming::Request { method, params, .. } | Incoming::Notification { method, params }) =
        message;

    (method, params.map(|params| params.parse().unwrap()))
}
