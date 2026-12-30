//! Tests subscription setup, delivery and release.

use std::num::NonZeroUsize;

use kelson_jsonrpc::{
    Connection, ConnectionBuilder, ConnectionError, Incoming, Message, ProtocolError, Subscription,
    extension,
};
use serde_json::{Value, json};
use tokio::{task::yield_now, time::timeout};

use super::support::{LIMIT, pair, pair_with, raw};

const QUEUE_CAPACITY: usize = 32;

// An application may keep a subscription where threads share it.
#[test]
fn a_subscription_is_static_and_thread_safe() {
    fn check<T: Send + Sync + Unpin + 'static>() {}
    check::<Subscription>();
}

#[tokio::test]
async fn subscription_recovers_after_refusal_and_buffers_early_events() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair_with(small_queues());
        peer.negotiate(&mut client).await;

        let reject = async {
            let id = peer
                .request("kelson/subscribe", Some(json!({"topics":["a"]})))
                .await;
            peer.fail(id, ProtocolError::InvalidParams).await;
        };

        let (result, ()) = tokio::join!(client.subscribe(&["a"], None), reject);
        assert!(matches!(result, Err(ConnectionError::Remote(_))));

        for seq in [41, 42] {
            let event =
                json!({"specversion":"1.0","type":"a","id":seq.to_string(),"source":"/demo"});
            let accept = async {
                let params = json!({"topics":["a","b"],"from_seq":seq});
                let id = peer.request("kelson/subscribe", Some(params)).await;
                peer.send(Message::Notification {
                    method: "kelson/event".into(),
                    params: Some(raw(event.clone())),
                })
                .await;
                peer.reply(id, Value::Null).await;
            };

            let (result, ()) = tokio::join!(client.subscribe(&["a", "b"], Some(seq)), accept);
            let mut subscription = result.unwrap_or_else(|error| panic!("seq={seq}: {error:?}"));

            let second = client.subscribe(&["a"], None).await;
            assert!(
                matches!(second, Err(ConnectionError::AlreadySubscribed)),
                "seq={seq}: {second:?}"
            );
            assert_eq!(subscription.recv().await.unwrap(), event);
            subscription.ack(seq).await.unwrap();
            peer.notification("kelson/ack", json!({"seq":seq})).await;

            let end = async {
                let id = peer.request("kelson/unsubscribe", None).await;
                // The slot stays taken until the peer confirms.
                let early = peer.not_sent(client.subscribe(&["a"], None)).await;
                assert!(
                    matches!(early, Err(ConnectionError::AlreadySubscribed)),
                    "seq={seq}: {early:?}"
                );
                for _ in 0..QUEUE_CAPACITY + 1 {
                    peer.send(Message::Notification {
                        method: extension::EVENT.into(),
                        params: Some(raw(event.clone())),
                    })
                    .await;
                }

                peer.reply(id, Value::Null).await;
            };

            let (result, ()) = tokio::join!(subscription.unsubscribe(), end);
            result.unwrap_or_else(|error| panic!("seq={seq}: {error:?}"));
        }

        // An early subscribe that was queued anyway would arrive ahead of this one.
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
async fn a_subscription_reports_the_start_position_the_peer_sends() {
    timeout(LIMIT, async {
        // A peer that reports no position leaves it unknown.
        for (result, expected) in [(json!({"from_seq":27}), Some(27)), (Value::Null, None)] {
            let (mut client, mut peer) = pair();
            peer.negotiate(&mut client).await;

            let accept = async {
                let id = peer
                    .request(extension::SUBSCRIBE, Some(json!({"topics":["a"]})))
                    .await;
                peer.reply(id, result.clone()).await;
            };

            let (subscription, ()) = tokio::join!(client.subscribe(&["a"], None), accept);
            assert_eq!(subscription.unwrap().from_seq(), expected, "{result}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn an_event_overflow_fails_the_connection_after_the_queued_events() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair_with(small_queues());
        peer.negotiate(&mut client).await;
        let mut subscription = peer.subscribe(&client).await;

        for n in 0..QUEUE_CAPACITY + 1 {
            peer.event(json!({"n": n})).await;
        }

        // The client may have closed the pipe by now, so the write is not checked.
        let _ = peer.writer.send(&marker()).await;

        let received = client.recv().await;
        assert!(
            matches!(received, Err(ConnectionError::Overflow)),
            "{received:?}"
        );
        for n in 0..QUEUE_CAPACITY {
            assert_eq!(subscription.recv().await.unwrap(), json!({"n": n}));
        }

        let end = subscription.recv().await;
        assert!(matches!(end, Err(ConnectionError::Overflow)), "{end:?}");
        assert!(end.unwrap_err().is_transient());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_non_object_event_ends_the_connection() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        peer.negotiate(&mut client).await;
        let mut subscription = peer.subscribe(&client).await;

        peer.event(json!([1])).await;
        let result = subscription.recv().await;
        assert!(
            matches!(result, Err(ConnectionError::Protocol)),
            "{result:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_subscription_reports_failed_pings_and_acknowledgements() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        peer.negotiate(&mut client).await;
        let mut subscription = peer.subscribe(&client).await;

        let refuse = async {
            let id = peer.request(extension::PING, None).await;
            peer.fail(id, ProtocolError::InternalError).await;
        };

        let (result, ()) = tokio::join!(subscription.ping(), refuse);
        assert!(
            matches!(result, Err(ConnectionError::Remote(_))),
            "{result:?}"
        );

        drop(peer);
        // The events end once the client has seen the disconnect.
        let end = subscription.recv().await;
        assert!(matches!(end, Err(ConnectionError::Closed)), "{end:?}");
        let result = subscription.ack(1).await;
        assert!(matches!(result, Err(ConnectionError::Closed)), "{result:?}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dropping_a_live_subscription_closes_the_transport() {
    timeout(LIMIT, async {
        for resumed in [false, true] {
            let (mut client, mut peer) = pair();
            let subscription = if resumed {
                let mut reply = extension::initialize();
                reply["session_id"] = json!("saved");
                let params = reply.clone();
                reply["subscribed"] = json!(true);
                let accept = async {
                    let id = peer.request(extension::INITIALIZE, Some(params)).await;
                    peer.reply(id, reply).await;
                };

                let (result, ()) =
                    tokio::join!(client.resume("saved", extension::initialize()), accept);

                result.unwrap()
            } else {
                peer.negotiate(&mut client).await;

                peer.subscribe(&client).await
            };

            drop(subscription);
            let case = format!("resumed={resumed}");
            peer.expect_eof(&case).await;
            assert!(
                matches!(
                    client.call::<Value>("next", ()).await,
                    Err(ConnectionError::Closed)
                ),
                "{case}"
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_waiting_subscription_in_another_task_is_closed_with_its_client() {
    timeout(LIMIT, async {
        for shut_down in [false, true] {
            let case = format!("shut_down={shut_down}");
            let (mut client, mut peer) = pair();
            peer.negotiate(&mut client).await;
            let mut subscription = peer.subscribe(&client).await;

            let reader = tokio::spawn(async move {
                let end = subscription.recv().await;

                (subscription, end)
            });

            // Let the task start waiting.
            yield_now().await;
            if shut_down {
                client.shutdown().await.unwrap();
            } else {
                drop(client);
            }

            let (subscription, end) = reader.await.unwrap();
            assert!(
                matches!(end, Err(ConnectionError::Closed)),
                "{case}: {end:?}"
            );
            peer.expect_eof(&case).await;
            for result in [
                subscription.ping().await,
                subscription.ack(1).await,
                subscription.unsubscribe().await,
            ] {
                assert!(
                    matches!(result, Err(ConnectionError::Closed)),
                    "{case}: {result:?}"
                );
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn events_that_arrived_stay_readable_after_the_client_is_dropped() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        peer.negotiate(&mut client).await;
        let mut subscription = peer.subscribe(&client).await;
        let event = json!({"type": "queued"});
        peer.event(event.clone()).await;
        peer.send(marker()).await;
        assert!(matches!(
            client.recv().await.unwrap(),
            Incoming::Notification { method, params: None } if method == "marker"
        ));

        drop(client);

        assert_eq!(subscription.recv().await.unwrap(), event);
        let end = subscription.recv().await;
        assert!(matches!(end, Err(ConnectionError::Closed)), "{end:?}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cancelling_setup_prevents_reuse_of_an_ambiguous_subscription() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        peer.negotiate(&mut client).await;

        tokio::select! {
            result = client.subscribe(&["a"], None) => panic!("{result:?}"),
            _ = peer.request("kelson/subscribe", Some(json!({"topics":["a"]}))) => {},
        }

        assert!(matches!(
            client.subscribe(&["b"], None).await,
            Err(ConnectionError::Closed)
        ));
        assert!(matches!(
            client.notify(&json!({"method": "ready"})).await,
            Err(ConnectionError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn refused_or_cancelled_unsubscribe_closes_the_connection() {
    timeout(LIMIT, async {
        for cancel in [false, true] {
            let (mut client, mut peer) = pair();
            peer.negotiate(&mut client).await;
            let end = peer.subscribe(&client).await.unsubscribe();

            if cancel {
                tokio::select! {
                    result = end => panic!("{result:?}"),
                    _ = peer.request(extension::UNSUBSCRIBE, None) => {},
                }
            } else {
                let reject = async {
                    let id = peer.request(extension::UNSUBSCRIBE, None).await;
                    peer.fail(id, ProtocolError::InternalError).await;
                };

                let (result, ()) = tokio::join!(end, reject);
                assert!(matches!(result, Err(ConnectionError::Remote(_))));
            }

            assert!(
                matches!(
                    client.call::<Value>("next", ()).await,
                    Err(ConnectionError::Closed)
                ),
                "cancel={cancel}"
            );
        }
    })
    .await
    .unwrap();
}

// Returns a builder whose inbound queues hold `QUEUE_CAPACITY` messages.
fn small_queues() -> ConnectionBuilder {
    Connection::builder().receive_buffer_capacity(NonZeroUsize::new(QUEUE_CAPACITY).unwrap())
}

// Returns a peer notification that shows how far the client has read.
fn marker() -> Message {
    Message::Notification {
        method: "marker".into(),
        params: None,
    }
}
