//! Checks which operations and retry hints require a negotiated connection.

use std::time::Duration;

use kelson_error::{Error, Kind};
use kelson_jsonrpc::{
    Connection, ConnectionError, Id, JsonRpcError, Message, MessageLimit, encode, extension,
};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::support::{LIMIT, pair, pair_with, raw};

#[tokio::test]
async fn incompatible_peer_stays_plain_until_explicit_negotiation() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        assert!(matches!(
            client.subscribe(&["a"], None).await,
            Err(ConnectionError::Unsupported)
        ));

        let reject = async {
            let id = peer
                .request("initialize", Some(extension::initialize()))
                .await;
            peer.reply(id, json!({"version":1})).await;
        };

        let (result, ()) = tokio::join!(client.initialize(extension::initialize()), reject);
        assert!(matches!(result, Err(ConnectionError::Unsupported)));
        assert!(matches!(
            client.call::<Value>("kelson/ping", ()).await,
            Err(ConnectionError::Unsupported)
        ));

        // The connection still carries plain calls and can negotiate later.
        let reply = async {
            let id = peer.request("get", None).await;
            peer.reply(id, json!("plain")).await;
        };

        let (result, ()) = tokio::join!(client.call::<Value>("get", ()), reply);
        assert_eq!(result.unwrap(), "plain");
        peer.negotiate(&mut client).await;

        // Negotiation lets plain calls use the `kelson/` methods.
        let reply = async {
            let id = peer.request("kelson/ping", None).await;
            peer.reply(id, Value::Null).await;
        };

        let (result, ()) = tokio::join!(client.call::<Value>("kelson/ping", ()), reply);
        assert_eq!(result.unwrap(), Value::Null);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn remote_retry_hints_apply_only_after_negotiation() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        let failure = JsonRpcError {
            code: 8,
            message: "busy".into(),
            data: Some(json!({"retry_after_ms":75})),
        };
        for negotiated in [false, true] {
            if negotiated {
                peer.negotiate(&mut client).await;
            }

            let fail = async {
                let id = peer.request("get", None).await;
                peer.fail(id, failure.clone()).await;
            };

            let (result, ()) = tokio::join!(client.call::<Value>("get", ()), fail);
            let error = Error::from(result.unwrap_err());

            assert_eq!(error.kind(), Kind::Unavailable);
            assert_eq!(
                error.retry_after(),
                negotiated.then_some(Duration::from_millis(75)),
                "negotiated={negotiated}"
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn initialize_exchanges_application_fields_with_the_peer() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        let mut params = extension::initialize();
        params["token"] = json!("secret");
        let mut reply = extension::initialize();
        reply["session_id"] = json!("saved");

        let accept = async {
            let id = peer
                .request(extension::INITIALIZE, Some(params.clone()))
                .await;
            peer.reply(id, reply.clone()).await;
        };

        let (result, ()) = tokio::join!(client.initialize(params.clone()), accept);
        assert_eq!(result.unwrap(), reply);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn operations_the_client_refuses_never_reach_the_peer() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        let result = peer.not_sent(client.initialize(json!({"version":1}))).await;
        assert!(
            matches!(result, Err(ConnectionError::Unsupported)),
            "{result:?}"
        );
        peer.negotiate(&mut client).await;

        let result = peer
            .not_sent(client.initialize(extension::initialize()))
            .await;
        assert!(
            matches!(result, Err(ConnectionError::AlreadyNegotiated)),
            "{result:?}"
        );

        for topics in [&[][..], &[""][..], &["a", ""][..]] {
            let result = peer.not_sent(client.subscribe(topics, None)).await;
            assert!(
                matches!(result, Err(ConnectionError::Protocol)),
                "{topics:?}: {result:?}"
            );
        }

        for method in [extension::SUBSCRIBE, extension::UNSUBSCRIBE] {
            let note = json!({"method": method});
            let result = peer.not_sent(client.notify(&note)).await;
            assert!(
                matches!(result, Err(ConnectionError::Unsupported)),
                "notify {method}: {result:?}"
            );
            let result = peer.not_sent(client.call::<Value>(method, ())).await;
            assert!(
                matches!(result, Err(ConnectionError::Unsupported)),
                "call {method}: {result:?}"
            );
        }

        // A refused message that was queued anyway would arrive ahead of this one.
        client
            .notify(&json!({"method": "next", "params": {}}))
            .await
            .unwrap();
        peer.notification("next", json!({})).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_limit_that_fits_negotiation_fits_the_cancellation_of_any_id() {
    timeout(LIMIT, async {
        // The cancellation is encoded on drop and skipped if it does not fit.
        let initialize = Message::Request {
            id: Id::String("1".into()),
            method: extension::INITIALIZE.into(),
            params: Some(raw(extension::initialize())),
        };
        let limit = MessageLimit::new(encode(&initialize).unwrap().len()).unwrap();
        let cancel = Message::Notification {
            method: extension::CANCEL.into(),
            params: Some(raw(json!({"id": Id::String(u64::MAX.to_string())}))),
        };
        limit.encode(&cancel).unwrap();

        let (mut client, mut peer) = pair_with(Connection::builder().max_message_size(limit));
        peer.negotiate(&mut client).await;

        let id = tokio::select! {
            result = client.call::<Value>("abort", ()) => panic!("{result:?}"),
            id = peer.request("abort", None) => id,
        };

        peer.notification(extension::CANCEL, json!({"id": id}))
            .await;
    })
    .await
    .unwrap();
}
