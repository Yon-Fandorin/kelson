//! Checks concurrent calls, cancellation and competing receivers.

use std::pin::pin;

use futures_util::{future::join_all, poll};
use kelson_jsonrpc::{Connection, ConnectionError, Incoming, TryRecvError};
use serde_json::{Value, json};
use tokio::{sync::watch, time::timeout};

use super::support::{LIMIT, barrier, call_of, connected_pairs, incoming, jobs, note};

#[tokio::test]
async fn concurrent_calls_to_a_busy_peer_all_succeed() {
    timeout(LIMIT, async {
        for count in [40, 64] {
            for (framing, caller, server) in connected_pairs(Connection::builder()).await {
                let (open, gate) = watch::channel(false);
                let test = async {
                    let mut calls = pin!(join_all(jobs(&caller, count)));
                    tokio::select! {
                        // The calls go first, so that each is queued ahead of the barrier's reply.
                        biased;
                        replies = &mut calls => panic!("{framing}: {replies:?}"),
                        () = barrier(&caller, &server) => {},
                    }

                    open.send(true).unwrap();

                    assert_echoed(framing, calls.await);
                };

                serve_while(&server, gate, test).await;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn calls_after_cancelled_calls_all_succeed() {
    timeout(LIMIT, async {
        for (framing, caller, server) in connected_pairs(Connection::builder()).await {
            let (open, gate) = watch::channel(false);
            let test = async {
                {
                    let mut abandoned = pin!(join_all(jobs(&caller, 40)));
                    tokio::select! {
                        biased;
                        replies = &mut abandoned => panic!("{framing}: {replies:?}"),
                        () = barrier(&caller, &server) => {},
                    }
                }

                // The abandoned requests still wait at the peer, ahead of these.
                let mut calls = pin!(join_all(jobs(&caller, 40)));
                tokio::select! {
                    biased;
                    replies = &mut calls => panic!("{framing}: {replies:?}"),
                    () = barrier(&caller, &server) => {},
                }

                open.send(true).unwrap();

                assert_echoed(framing, calls.await);
            };

            serve_while(&server, gate, test).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn try_recv_leaves_a_queued_message_for_the_waiting_receiver() {
    timeout(LIMIT, async {
        for (framing, peer, client) in connected_pairs(Connection::builder()).await {
            let mut waiting = pin!(client.recv());
            assert!(poll!(&mut waiting).is_pending());
            peer.notify(&call_of("note", json!([1]))).await.unwrap();
            barrier(&peer, &client).await;

            assert!(matches!(client.try_recv(), Err(TryRecvError::Empty)));
            assert_eq!(waiting.await.expect(framing), incoming(note(1)));
        }
    })
    .await
    .unwrap();
}

fn assert_echoed(framing: &str, replies: Vec<Result<Value, ConnectionError>>) {
    for (n, reply) in replies.into_iter().enumerate() {
        match reply {
            Ok(result) => assert_eq!(result, json!([n]), "{framing}"),
            Err(error) => panic!("{framing}: call {n}: {error}"),
        }
    }
}

// Runs `test` while `server` echoes the parameters of each request, one at a time, once `gate`
// is open.
async fn serve_while(
    server: &Connection,
    gate: watch::Receiver<bool>,
    test: impl Future<Output = ()>,
) {
    let serve = server.serve(|message| {
        let mut gate = gate.clone();
        async move {
            gate.wait_for(|open| *open).await.unwrap();
            let Incoming::Request { params, .. } = message else {
                panic!("expected a request, got {message:?}")
            };

            Ok(params.unwrap_or_default())
        }
    });

    tokio::select! {
        result = serve => panic!("the server stopped: {result:?}"),
        () = test => {},
    }
}
