//! Checks that a failed pong write or flush is reported exactly once after any ready result.

use std::{error::Error, io, pin::pin, task::Poll};

use futures_util::{SinkExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{
        Message as Frame,
        protocol::{
            Role,
            frame::{
                Frame as Fragment,
                coding::{Data, OpCode},
            },
        },
    },
};
use tokio::time::timeout;

use super::{
    gate::{FlushGate, gated_connection, is_injected_flush_error, update_gate},
    late_pong::{FIRST_BATCH_BYTES, LATE_PONG_SENT_BYTES, send_until_late_pong},
    support::{
        PIPE_BYTES, SERVER_PONG_BYTES, SMALL_LIMIT_BYTES, TIMEOUT, assert_receives, is_io_error,
        ping, poll_bounded, sample_text,
    },
};

#[tokio::test]
async fn a_failed_pong_flush_is_reported_once_by_the_next_call() {
    timeout(TIMEOUT, async {
        for call in [NextCall::Receive, NextCall::OversizedSend, NextCall::Close] {
            check_kept_flush_error(call).await.unwrap();
            check_unsplit_kept_flush_error(call).await.unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failed_pong_write_is_reported_once_after_any_ready_result() {
    timeout(TIMEOUT, async {
        let answer = sample_text("answer");
        // Each case specifies the frames already available and the first receive result.
        let first = || {
            Frame::Frame(Fragment::message(
                b"sample text message ".to_vec(),
                OpCode::Data(Data::Text),
                false,
            ))
        };
        let last = Frame::Frame(Fragment::message(
            b"payload: answer".to_vec(),
            OpCode::Data(Data::Continue),
            true,
        ));
        let cases = [
            (
                vec![Frame::text(answer.clone())],
                FirstResult::Message(answer.clone()),
            ),
            (vec![Frame::binary(b"{}".to_vec())], FirstResult::Binary),
            (vec![], FirstResult::Reset),
            (vec![ping(b'x')], FirstResult::Reset),
            (vec![Frame::Close(None)], FirstResult::Reset),
            (
                vec![ping(b'x'), Frame::text(answer.clone())],
                FirstResult::Reset,
            ),
            (vec![first(), last], FirstResult::Message(answer)),
            (vec![first()], FirstResult::Reset),
        ];
        for (input, expected) in cases {
            check_reset_during_receive(input, expected).await.unwrap();
        }
    })
    .await
    .unwrap();
}

// The call that follows a receive whose pong flush failed.
#[derive(Clone, Copy, Debug)]
enum NextCall {
    Receive,
    OversizedSend,
    Close,
}

async fn check_unsplit_kept_flush_error(call: NextCall) -> Result<(), Box<dyn Error>> {
    let limit = SMALL_LIMIT_BYTES;
    let (mut socket, mut peer, gate) = gated_connection(Role::Server, limit, PIPE_BYTES).await?;
    let answer = sample_text("answer");
    peer.send(ping(1)).await?;
    peer.send(Frame::text(answer.clone())).await?;
    gate.borrow_mut().flush = FlushGate::Failed(io::ErrorKind::BrokenPipe);
    assert_receives(&mut socket, &answer).await;
    gate.borrow_mut().flush = FlushGate::Open;

    let error = match call {
        NextCall::Receive => socket.recv_text().await.unwrap_err(),
        NextCall::OversizedSend => {
            let large = "x".repeat(SMALL_LIMIT_BYTES + 1);

            socket.send_text(large).await.unwrap_err()
        },
        NextCall::Close => {
            assert!(is_injected_flush_error(&socket.close().await.unwrap_err()));

            return Ok(());
        },
    };

    assert!(is_injected_flush_error(&error), "{call:?}: {error:?}");
    assert!(matches!(
        socket.recv_text().await,
        Err(WebSocketError::Closed)
    ));

    Ok(())
}

// Fails the flush of the late pong while a message is ready, then checks that `call` returns the
// failure once and before any validation.
async fn check_kept_flush_error(call: NextCall) -> Result<(), Box<dyn Error>> {
    let ((mut tx, mut rx, mut peer, gate), sent) = send_until_late_pong(|gate| {
        gate.allowance = Some(FIRST_BATCH_BYTES + SERVER_PONG_BYTES);
        gate.flush = FlushGate::BlockedWhenSpent;
    })
    .await?;
    sent?;

    let answer = sample_text("answer");
    peer.send(Frame::text(answer.clone())).await?;
    gate.borrow_mut().flush = FlushGate::Failed(io::ErrorKind::BrokenPipe);
    assert_eq!(rx.recv_text().await?, Some(answer));
    // The open gate cannot fail again, so only a kept error can reach the next call.
    gate.borrow_mut().flush = FlushGate::Open;

    let large = "x".repeat(SMALL_LIMIT_BYTES + 1);
    let reported = match call {
        NextCall::Receive => poll_bounded(pin!(rx.recv_text()))
            .await
            .map(|received| received.map(drop)),
        NextCall::OversizedSend => poll_bounded(pin!(tx.send_text(large))).await,
        NextCall::Close => {
            let closed = poll_bounded(pin!(tx.close())).await;
            assert!(
                matches!(
                    &closed,
                    Some(Err(error)) if is_injected_flush_error(error)
                ),
                "expected the injected flush error from the close, got {closed:?}"
            );

            return Ok(());
        },
    };

    assert!(
        matches!(
            &reported,
            Some(Err(error)) if is_injected_flush_error(error)
        ),
        "expected the injected flush error from {call:?}, got {reported:?}"
    );
    let received = poll_bounded(pin!(rx.recv_text())).await;
    assert!(
        matches!(received, Some(Err(WebSocketError::Closed))),
        "expected a closed connection after {call:?}, got {received:?}"
    );

    Ok(())
}

#[derive(Debug)]
enum FirstResult {
    Message(String),
    Binary,
    Reset,
}

// Checks the first read result and the retained reset when the late pong write fails.
async fn check_reset_during_receive(
    input: Vec<Frame>,
    expected: FirstResult,
) -> Result<(), Box<dyn Error>> {
    let ((_tx, mut rx, mut peer, gate), sent) = send_until_late_pong(|gate| {
        gate.allowance = Some(FIRST_BATCH_BYTES + LATE_PONG_SENT_BYTES);
    })
    .await?;
    sent?;

    let case = format!("{input:?}");
    for frame in input {
        peer.send(frame).await?;
    }

    update_gate(&gate, |gate| {
        gate.blocked = false;
        gate.allowance = None;
        gate.reset_next_write = true;
        gate.recorded_writes = Some(Vec::new());
    })?;
    let first = poll!(pin!(rx.recv_text()));
    let reset_first = matches!(expected, FirstResult::Reset);
    assert!(
        match (&expected, &first) {
            (FirstResult::Message(expected), Poll::Ready(Ok(Some(actual)))) => expected == actual,
            (FirstResult::Binary, Poll::Ready(Err(WebSocketError::Binary))) => true,
            (FirstResult::Reset, Poll::Ready(Err(error))) =>
                is_io_error(error, io::ErrorKind::ConnectionReset),
            _ => false,
        },
        "{case}: expected {expected:?}, got {first:?}"
    );
    if !reset_first {
        let reported = poll_bounded(pin!(rx.recv_text())).await;
        assert!(
            matches!(
                &reported,
                Some(Err(error)) if is_io_error(error, io::ErrorKind::ConnectionReset)
            ),
            "{case}: expected a connection reset, got {reported:?}"
        );
    }

    let received = poll_bounded(pin!(rx.recv_text())).await;
    assert!(
        matches!(received, Some(Err(WebSocketError::Closed))),
        "{case}: expected a closed connection, got {received:?}"
    );

    // The only write is the rest of the late pong, and it took the injected reset.
    let rest = vec![b'l'; SERVER_PONG_BYTES - LATE_PONG_SENT_BYTES];
    let state = gate.borrow();
    assert!(!state.reset_next_write, "{case}");
    assert_eq!(state.recorded_writes, Some(vec![rest]), "{case}");

    Ok(())
}
