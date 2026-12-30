//! Checks close requests and driver cleanup on the browser event loop.

use std::{future::ready, io, pin::pin, time::Duration};

use kelson_jsonrpc::{ConnectionError, extension, websocket::WebSocketError};
use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{assert_closed, assert_io, connect, sleep, within};

#[wasm_bindgen_test]
async fn close_with_releases_a_queued_ack_and_survives_the_subscription_drop() {
    let mut client = connect("/rpc").await;
    within(client.initialize(extension::initialize()))
        .await
        .unwrap();
    let mut subscription = within(client.subscribe(&["a"], None)).await.unwrap();
    within(subscription.recv()).await.unwrap();

    let mut close = pin!(client.close_with(1000, "done"));
    {
        // Queue the ack and request a close before the driver runs again.
        let mut ack = pin!(subscription.ack(1));
        tokio::select! {
            biased;
            result = &mut ack => panic!("ack completed without the driver: {result:?}"),
            () = ready(()) => {},
        }

        tokio::select! {
            biased;
            result = &mut close => panic!("close finished before the ack: {result:?}"),
            result = within(ack) => assert!(matches!(result, Err(ConnectionError::Closed))),
        }
    }

    assert!(matches!(
        within(subscription.recv()).await,
        Err(ConnectionError::Closed)
    ));
    drop(subscription);
    within(close).await.unwrap();
}

#[wasm_bindgen_test]
async fn close_with_waits_for_the_close_event_and_reports_a_missing_reply() {
    let client = connect("/close").await;
    let error = within(client.close_with(1000, "done")).await.unwrap_err();
    assert_io(&error, io::ErrorKind::ConnectionAborted);
}

#[wasm_bindgen_test]
async fn close_with_rejects_codes_outside_the_browser_ranges() {
    for code in [999, 1001, 1005, 2999, 5000] {
        let tag = format!("invalid-{code}");
        let client = connect(&format!("/rpc/{tag}")).await;
        let error = within(client.close_with(code, "invalid"))
            .await
            .unwrap_err();
        assert!(
            matches!(error, ConnectionError::WebSocket(WebSocketError::InvalidCloseCode(actual)) if actual == code)
        );
        assert!(!error.is_transient());
        assert_closed(&tag).await;
    }
}

#[wasm_bindgen_test]
async fn shutdown_closes_the_socket() {
    let client = connect("/rpc/shutdown").await;

    assert!(within(client.shutdown()).await.unwrap().is_none());

    assert_closed("shutdown").await;
}

#[wasm_bindgen_test]
async fn dropping_the_client_closes_the_socket() {
    let client = connect("/rpc/dropped-client").await;

    drop(client);

    assert_closed("dropped-client").await;
}

#[wasm_bindgen_test]
async fn dropping_the_client_interrupts_a_pending_read() {
    let client = connect("/rpc/reading").await;
    sleep(Duration::from_millis(100)).await;
    drop(client);
    assert_closed("reading").await;
}

#[wasm_bindgen_test]
async fn cancelling_a_close_interrupts_the_handshake() {
    let client = connect("/rpc/cancel-close").await;
    let mut close = Box::pin(client.close_with(1000, "done"));
    tokio::select! {
        biased;
        result = &mut close => panic!("close completed before the driver ran: {result:?}"),
        () = ready(()) => {},
    }
    drop(close);
    assert_closed("cancel-close").await;
}

#[wasm_bindgen_test]
async fn shutdown_waits_for_the_driver_to_release_the_socket() {
    let client = connect("/rpc/release").await;
    let mut shutdown = pin!(client.shutdown());
    tokio::select! {
        biased;
        result = &mut shutdown => panic!("shutdown completed before the driver ran: {result:?}"),
        () = ready(()) => {},
    }
    assert!(within(shutdown).await.unwrap().is_none());
    assert_closed("release").await;
}
