//! Checks how a fresh connection takes over a saved subscription.

use std::pin::pin;

use kelson_jsonrpc::{ConnectionError, Id, Incoming, Message, ProtocolError, extension};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::support::{LIMIT, pair, raw};

#[tokio::test]
async fn resume_rejection_before_setup_leaves_the_connection_usable() {
    timeout(LIMIT, async {
        for (negotiated, session_id, params) in [
            (true, "saved", extension::initialize()),
            (false, "saved", json!({})),
            (false, "", extension::initialize()),
            (false, " \t\n", extension::initialize()),
        ] {
            let (mut client, mut peer) = pair();
            if negotiated {
                peer.negotiate(&mut client).await;
            }

            let supported = extension::supports_kelson(&params);
            let result = client.resume(session_id, params).await;
            assert!(
                matches!(
                    (negotiated, supported, &result),
                    (true, _, Err(ConnectionError::AlreadyNegotiated))
                        | (false, false, Err(ConnectionError::Unsupported))
                        | (false, true, Err(ConnectionError::Protocol))
                ),
                "resume with session ID {session_id:?} and negotiated={negotiated}: {result:?}"
            );

            let reply = async {
                let id = peer.request("next", None).await;
                peer.reply(id, json!("ready")).await;
            };

            let (result, ()) = tokio::join!(client.call::<Value>("next", ()), reply);
            assert_eq!(result.unwrap(), json!("ready"));
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_second_resume_is_refused_while_the_first_is_in_progress() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let mut params = extension::initialize();
        params["session_id"] = json!("saved");
        let mut first = pin!(client.resume("saved", extension::initialize()));
        tokio::select! {
            result = &mut first => panic!("{result:?}"),
            _ = peer.request(extension::INITIALIZE, Some(params)) => {},
        }

        let second = peer
            .not_sent(client.resume("saved", extension::initialize()))
            .await;
        assert!(
            matches!(second, Err(ConnectionError::AlreadySubscribed)),
            "{second:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn resume_routes_the_first_event_before_the_caller_polls_again() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let mut initialize = extension::initialize();
        initialize["token"] = json!("secret");
        let mut params = initialize.clone();
        params["session_id"] = json!("saved");
        let resume = client.resume("saved", initialize);
        tokio::pin!(resume);
        let id = tokio::select! {
            result = &mut resume => panic!("unexpected resume result: {result:?}"),
            id = peer.request(extension::INITIALIZE, Some(params.clone())) => id,
        };

        let mut reply = params;
        reply["subscribed"] = json!(true);
        peer.reply(id, reply).await;
        peer.send(Message::Notification {
            method: extension::EVENT.into(),
            params: Some(raw(json!({"sequence":"27"}))),
        })
        .await;

        // Keep resume unpolled until the reader has routed the preceding event.
        let reverse = Id::String("reverse".into());
        peer.send(Message::Request {
            id: reverse.clone(),
            method: "confirm".into(),
            params: None,
        })
        .await;
        let Incoming::Request { id, .. } = client.recv().await.unwrap() else {
            panic!("expected a request")
        };
        assert_eq!(id, reverse);

        let mut subscription = resume.await.unwrap();
        assert_eq!(subscription.from_seq(), None);
        assert_eq!(subscription.recv().await.unwrap()["sequence"], "27");
        client.respond(id, Ok(Value::Bool(true))).await.unwrap();
        assert_eq!(
            peer.reader.recv().await.unwrap(),
            Some(Message::Success {
                id: reverse,
                result: raw(Value::Bool(true)),
            })
        );

        let ping = async {
            let id = peer.request(extension::PING, None).await;
            peer.reply(id, Value::Null).await;
        };

        let (result, ()) = tokio::join!(subscription.ping(), ping);
        result.unwrap();
        subscription.ack(27).await.unwrap();
        peer.notification(extension::ACK, json!({"seq":27})).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn resume_rejects_an_unconfirmed_binding_and_cancellation_stops_the_transport() {
    timeout(LIMIT, async {
        let mut params = extension::initialize();
        params["session_id"] = json!("saved");
        for (session, subscribed, enabled) in [
            ("stale", Some(true), true),
            ("saved", Some(false), true),
            // The field can also be missing.
            ("saved", None, true),
            ("saved", Some(true), false),
            // A peer without the extensions confirms no session either.
            ("stale", None, false),
        ] {
            let (client, mut peer) = pair();
            let reject = async {
                let id = peer
                    .request(extension::INITIALIZE, Some(params.clone()))
                    .await;
                let mut reply = extension::initialize();
                reply["session_id"] = json!(session);
                if let Some(subscribed) = subscribed {
                    reply["subscribed"] = json!(subscribed);
                }

                reply["capabilities"]["kelson"] = json!(enabled);
                peer.reply(id, reply).await;
            };

            let (result, ()) =
                tokio::join!(client.resume("saved", extension::initialize()), reject);
            let case = format!("session={session} subscribed={subscribed:?} enabled={enabled}");
            let expected = |error: &ConnectionError| match error {
                ConnectionError::Unsupported => !enabled,
                ConnectionError::Protocol => enabled,
                _ => false,
            };

            assert!(result.as_ref().is_err_and(expected), "{case}: {result:?}");
            drop(result);
            let later = client.call::<Value>("other", ()).await;
            assert!(later.as_ref().is_err_and(expected), "{case}: {later:?}");
        }

        let (client, mut peer) = pair();
        tokio::select! {
            result = client.resume("saved", extension::initialize()) => panic!("{result:?}"),
            _ = peer.request(extension::INITIALIZE, Some(params)) => {},
        }

        assert!(matches!(
            client.call::<Value>("other", ()).await,
            Err(ConnectionError::Closed)
        ));
        peer.expect_eof("cancelled resume").await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_refused_resume_closes_the_fresh_connection() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let reject = async {
            let mut params = extension::initialize();
            params["session_id"] = json!("expired");
            let id = peer.request(extension::INITIALIZE, Some(params)).await;
            peer.fail(id, ProtocolError::InvalidParams).await;
        };

        let (result, ()) = tokio::join!(client.resume("expired", extension::initialize()), reject);
        let Err(ConnectionError::Remote(refusal)) = result else {
            panic!("expected a refusal, got {result:?}")
        };
        assert_eq!(refusal.propagate().code, -32602);
        assert!(matches!(
            client.call::<Value>("next", ()).await,
            Err(ConnectionError::Closed)
        ));
    })
    .await
    .unwrap();
}
