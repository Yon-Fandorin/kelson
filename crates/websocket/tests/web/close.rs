//! Checks close codes and what happens when the application drops the socket.

use std::{cell::Cell, io, rc::Rc, time::Duration};

use kelson_websocket::{WebSocketError, WebSocketSender};
use wasm_bindgen_test::wasm_bindgen_test;
use web_sys::{
    EventTarget, js_sys,
    wasm_bindgen::{JsCast, closure::Closure},
};

use super::support::{assert_closed, connect, sleep, within};

#[wasm_bindgen_test]
async fn close_with_sends_a_code_and_truncates_the_reason_before_a_partial_character() {
    let reason = format!("{}끝", "x".repeat(121));
    for code in [1000, 3000, 4999] {
        let path = format!("/close?code={code}");
        let socket = connect(&path).await;
        within(socket.close_with(code, &reason)).await.unwrap();
    }
}

#[wasm_bindgen_test]
async fn local_close_discards_input_and_wakes_the_other_half() {
    let (mut sender, mut receiver) = connect("/echo").await.split();
    queue_echo(&mut sender).await;
    let (closed, read) =
        within(async { tokio::join!(biased; sender.close(), receiver.recv_text()) }).await;
    closed.unwrap();
    assert!(matches!(read, Err(WebSocketError::Closed)));
    assert_eq!(receiver.peer_close_code(), None);
}

#[wasm_bindgen_test]
async fn close_with_waits_for_the_close_event_and_reports_a_missing_reply() {
    let client = connect("/close").await;
    let error = within(client.close_with(1000, "done")).await.unwrap_err();
    assert!(
        matches!(error, WebSocketError::Io(cause) if cause.kind() == io::ErrorKind::ConnectionAborted)
    );
}

#[wasm_bindgen_test]
async fn close_with_rejects_codes_outside_the_browser_ranges() {
    for code in [999, 1001, 1005, 2999, 5000] {
        let tag = format!("invalid-{code}");
        let client = connect(&format!("/echo/{tag}")).await;
        let error = within(client.close_with(code, "invalid"))
            .await
            .unwrap_err();
        assert!(matches!(error, WebSocketError::InvalidCloseCode(found) if found == code));
        assert!(!error.is_transient());
        assert_closed(&tag).await;
    }
}

#[wasm_bindgen_test]
async fn dropping_the_receiver_keeps_the_sender_open_past_the_queue_limit() {
    let (mut sender, receiver) = connect("/echo/send-only").await.split();
    queue_echo(&mut sender).await;
    drop(receiver);
    for _ in 0..1025 {
        sender.send_text("echo").await.unwrap();
    }

    // The browser answers the ping only after receiving all the echoes.
    sender.send_text("ping").await.unwrap();
    let mut control = connect("/echo").await;
    control.send_text("pong/send-only").await.unwrap();
    let pong = within(control.recv_text()).await.unwrap();

    sender.send_text("still open").await.unwrap();
    assert_eq!(pong.as_deref(), Some("true"));
    assert_eq!(sender.queued_messages(), 0);
    within(sender.close()).await.unwrap();
}

#[wasm_bindgen_test]
async fn dropping_the_last_half_closes_the_socket() {
    let (mut sender, receiver) = connect("/echo/dropped").await.split();
    drop(receiver);
    sender.send_text("still open").await.unwrap();
    drop(sender);
    assert_closed("dropped").await;
}

// A later event would call a freed handler and report a page error.
#[wasm_bindgen_test]
async fn a_dropped_socket_leaves_no_handler_to_later_events() {
    let errors = count_page_errors();
    let socket = connect("/echo/late-events").await;
    drop(socket);

    assert_closed("late-events").await;
    sleep(Duration::from_millis(500)).await;
    assert_eq!(errors.get(), 0);
}

async fn queue_echo(sender: &mut WebSocketSender) {
    sender.send_text("queued").await.unwrap();
    within(async {
        while sender.queued_messages() == 0 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

// Counts the errors that the page reports as uncaught from now on.
fn count_page_errors() -> Rc<Cell<usize>> {
    let errors = Rc::new(Cell::new(0));
    let listener = Closure::<dyn FnMut()>::new({
        let errors = errors.clone();

        move || errors.set(errors.get() + 1)
    });

    js_sys::global()
        .unchecked_into::<EventTarget>()
        .add_event_listener_with_callback("error", listener.as_ref().unchecked_ref())
        .unwrap();
    // The page keeps the listener until the run ends.
    listener.forget();

    errors
}
