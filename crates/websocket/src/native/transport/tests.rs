use std::{
    future::poll_fn,
    task::{Context, Waker},
};

use tokio::{
    io::duplex,
    task::{coop, yield_now},
};

use super::Transport;

// Tokio refuses a task that used up its budget, which must not pass for a full transport. The
// write that follows would otherwise count as a sign of life.
#[tokio::test]
async fn a_refusal_for_the_task_budget_is_not_a_full_transport() {
    let (near, _far) = duplex(64);
    let mut transport = Transport::new(near);
    while coop::has_budget_remaining() {
        coop::consume_budget().await;
    }

    let mut context = Context::from_waker(Waker::noop());
    assert!(transport.poll_write(&mut context, b"ping").is_pending());
    yield_now().await;

    let written = poll_fn(|cx| transport.poll_write(cx, b"ping")).await;
    assert_eq!(written.unwrap(), 4);
    assert!(!transport.take_restart());
}
