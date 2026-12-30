//! Tests browser connections, message exchange and size limits.

use std::{io, panic::UnwindSafe, time::Duration};

use kelson_jsonrpc::{
    CodecError, Connection, ConnectionBuilder, ConnectionError, Incoming, extension,
    websocket::WebSocketError,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use wasm_bindgen_test::wasm_bindgen_test;
use web_sys::js_sys;

use super::support::{
    MIB, Note, assert_closed, assert_io, connect, connect_with, method_and_params, sleep, wait,
    within,
};

#[wasm_bindgen_test]
fn the_client_is_send_sync_and_unwind_safe() {
    fn check<T: Send + Sync + UnwindSafe>() {}

    check::<Connection>();
    check::<ConnectionBuilder>();
}

#[wasm_bindgen_test]
async fn calls_notifications_and_receives_pass_both_ways() {
    let client = connect("/rpc").await;

    let echoed: Value = within(client.call("echo", ["한글"])).await.unwrap();
    assert_eq!(echoed, json!(["한글"]));

    within(client.notify(&Note::Tell(vec!["hello".into()])))
        .await
        .unwrap();
    let told = within(client.recv()).await.unwrap();
    assert_eq!(method_and_params(told), ("told".into(), json!(["hello"])));

    let mut stream = within(client.call_stream("stream", ())).await.unwrap();
    for item in ["first", "second"] {
        let message = within(stream.recv()).await.unwrap().unwrap();
        assert_eq!(method_and_params(message), ("item".into(), json!([item])));
    }

    assert!(within(stream.recv()).await.unwrap().is_none());
    assert_eq!(stream.reply::<String>().unwrap(), "done");

    assert!(within(client.shutdown()).await.unwrap().is_none());
}

#[wasm_bindgen_test]
async fn a_subscription_receives_the_events_of_a_kelson_peer() {
    let mut client = connect("/rpc/with-subscription").await;
    within(client.initialize(extension::initialize()))
        .await
        .unwrap();

    let mut subscription = within(client.subscribe(&["a"], None)).await.unwrap();

    let event = within(subscription.recv()).await.unwrap();
    assert_eq!(event, json!({"type": "ready"}));
    drop(client);
    assert_closed("with-subscription").await;
    assert!(matches!(
        within(subscription.recv()).await,
        Err(ConnectionError::Closed)
    ));
}

#[wasm_bindgen_test]
async fn a_handler_serves_the_requests_of_the_peer() {
    let client = connect("/rpc").await;
    let (answered, mut answer) = mpsc::channel(1);
    let serve = client.serve(|message| {
        let answered = answered.clone();

        async move {
            match message {
                Incoming::Request { .. } => Ok("yes"),
                Incoming::Notification { .. } => {
                    let _ = answered.send(method_and_params(message)).await;

                    Ok("")
                },
            }
        }
    });

    within(client.notify(&Note::AskMe)).await.unwrap();

    within(async {
        tokio::select! {
            result = serve => panic!("{result:?}"),
            received = answer.recv() => {
                assert_eq!(received.unwrap(), ("answered".into(), json!(["yes"])));
            },
        }
    })
    .await;
}

#[wasm_bindgen_test]
async fn a_peer_that_closes_ends_the_connection() {
    let client = connect("/rpc").await;

    within(client.notify(&Note::Close)).await.unwrap();

    let end = within(client.on_disconnect()).await;
    assert_eq!(end.peer_close_code(), Some(1008));
    assert!(matches!(end.error(), ConnectionError::Closed));

    let error = within(client.recv()).await.unwrap_err();
    assert!(matches!(error, ConnectionError::Closed), "{error:?}");
    let error = within(client.call::<Value>("echo", ())).await.unwrap_err();
    assert!(matches!(error, ConnectionError::Closed), "{error:?}");
    let error = within(client.close_with(1000, "done")).await.unwrap_err();
    assert!(matches!(error, ConnectionError::Closed), "{error:?}");
}

#[wasm_bindgen_test]
async fn a_connection_that_breaks_off_is_told_apart() {
    let client = connect("/rpc").await;

    within(client.notify(&Note::Drop)).await.unwrap();

    assert_eq!(within(client.on_disconnect()).await.peer_close_code(), None);

    let error = within(client.recv()).await.unwrap_err();
    assert_io(&error, io::ErrorKind::ConnectionAborted);
    assert!(error.is_transient());
}

// The browser stays in the closing handshake for a while, so one of these sends meets it. That
// send waits for the close event instead of reporting success.
#[wasm_bindgen_test]
async fn a_send_during_the_closing_handshake_waits_and_fails() {
    let client = connect("/closing").await;

    let waited = within(async {
        loop {
            let started = js_sys::Date::now();
            if client.notify(&Note::Close).await.is_err() {
                break js_sys::Date::now() - started;
            }

            sleep(Duration::from_millis(100)).await;
        }
    })
    .await;

    assert!(waited > 500.0, "{waited}");
}

#[wasm_bindgen_test]
async fn a_binary_message_ends_the_connection() {
    let client = connect("/raw/binary").await;

    within(client.notify(&Note::Binary)).await.unwrap();

    let error = within(client.recv()).await.unwrap_err();
    assert!(
        matches!(error, ConnectionError::WebSocket(WebSocketError::Binary)),
        "{error:?}"
    );
    assert_closed("binary").await;
}

#[wasm_bindgen_test]
async fn a_message_without_jsonrpc_needs_the_setting() {
    let bare = vec![r#"{"method":"bare"}"#.to_owned()];

    let strict = connect("/raw").await;
    within(strict.notify(&Note::Text(bare.clone())))
        .await
        .unwrap();
    let error = within(strict.recv()).await.unwrap_err();
    assert!(
        matches!(error, ConnectionError::Decode(CodecError::InvalidMessage)),
        "{error:?}"
    );

    let lenient = connect_with(Connection::builder().allow_missing_jsonrpc(), "/raw").await;
    within(lenient.notify(&Note::Text(bare))).await.unwrap();
    let received = within(lenient.recv()).await.unwrap();
    assert_eq!(method_and_params(received), ("bare".into(), Value::Null));
}

#[wasm_bindgen_test]
async fn shutdown_interrupts_a_send_while_the_peer_does_not_read() {
    let client = connect("/deaf/sending").await;
    let big = Note::Big(vec!["x".repeat(MIB)]);

    // Everything on the way holds far less than this.
    let mut sent = 0;
    while sent < 64 {
        let notify = client.notify(&big);
        if wait(Duration::from_millis(500), notify).await.is_none() {
            break;
        }

        sent += 1;
    }

    assert!(sent < 64, "no send waited");
    // The send that waits does not hold up what arrives.
    let message = within(client.recv()).await.unwrap();
    assert_eq!(
        method_and_params(message),
        ("still_here".into(), Value::Null)
    );
    assert!(within(client.shutdown()).await.unwrap().is_none());
    assert_closed("sending").await;
}
