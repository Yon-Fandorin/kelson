use std::{error::Error, io};

use futures_util::{SinkExt, StreamExt};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{
        Message as Frame,
        protocol::{CloseFrame, Role, frame::coding::CloseCode},
    },
};
use tokio::{
    io::{AsyncWriteExt, BufWriter, duplex},
    time::timeout,
};

use super::support::is_reset_without_close;
use crate::{
    gate::{FlushGate, gated_connection},
    support::{
        PIPE_BYTES, TIMEOUT, assert_next_frames, assert_stream_dropped, connect, is_io_error,
        sample_text, upgrade,
    },
};

#[tokio::test]
async fn recv_reports_a_connection_dropped_without_a_close_frame() {
    timeout(TIMEOUT, async {
        let (mut server, mut client) = connect().await.unwrap();
        client.get_mut().shutdown().await.unwrap();

        let received = server.recv_text().await;
        assert!(
            matches!(&received, Err(error) if is_reset_without_close(error)),
            "{received:?}"
        );
        assert!(matches!(
            server.recv_text().await,
            Err(WebSocketError::Closed)
        ));
        assert_stream_dropped(&mut client).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_peer_close_is_answered_and_further_sends_fail() {
    timeout(TIMEOUT, async {
        let (mut server, mut client) = connect().await.unwrap();
        client.close(None).await.unwrap();

        assert_eq!(server.recv_text().await.unwrap(), None);
        assert_eq!(client.next().await.unwrap().unwrap(), Frame::Close(None));
        assert!(matches!(
            server.send_text(sample_text("late")).await,
            Err(WebSocketError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn peer_close_flushes_the_underlying_stream() {
    timeout(TIMEOUT, async {
        let (server, client) = duplex(PIPE_BYTES);
        let (mut server, mut client) = upgrade(BufWriter::new(server), client).await.unwrap();
        client.close(None).await.unwrap();
        assert_eq!(server.recv_text().await.unwrap(), None);
        assert_eq!(client.next().await.unwrap().unwrap(), Frame::Close(None));
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn peer_close_needs_only_one_transport_flush() {
    for role in [Role::Server, Role::Client] {
        for split in [false, true] {
            let (mut socket, mut peer, gate) =
                gated_connection(role, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                    .await
                    .unwrap();
            peer.close(None).await.unwrap();
            gate.borrow_mut().flush = FlushGate::BlockedAfterOne;
            let receive = async {
                if split {
                    socket.split().1.recv_text().await
                } else {
                    socket.recv_text().await
                }
            };

            assert_eq!(timeout(TIMEOUT, receive).await.unwrap().unwrap(), None);
            assert_next_frames(&mut peer, [Frame::Close(None)]).await;
        }
    }
}

#[tokio::test]
async fn peer_close_reports_a_failed_buffer_flush() {
    timeout(TIMEOUT, async {
        let (server, client) = duplex(PIPE_BYTES);
        let (mut server, mut client) = upgrade(BufWriter::new(server), client).await.unwrap();
        client.close(None).await.unwrap();
        drop(client);

        let received = server.recv_text().await;
        assert!(
            matches!(&received, Err(error) if is_io_error(error, io::ErrorKind::BrokenPipe)),
            "{received:?}"
        );
        assert!(matches!(
            server.recv_text().await,
            Err(WebSocketError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn peer_close_reports_a_failed_reply_write_at_the_smallest_limit() {
    timeout(TIMEOUT, async {
        let limit = 0;
        let reason: String = ('!'..='~').cycle().take(123).collect();
        let status = 1000_u16.to_be_bytes();
        let payload = [status.as_slice(), reason.as_bytes()].concat();
        let close_cases = [
            (None, Vec::new()),
            (
                Some(CloseFrame {
                    code: CloseCode::Normal,
                    reason: reason.into(),
                }),
                payload,
            ),
        ];

        for role in [Role::Server, Role::Client] {
            for (close, payload) in &close_cases {
                for reset_close_write in [true, false] {
                    check_peer_close_reply(role, limit, close.clone(), payload, reset_close_write)
                        .await
                        .unwrap();
                }
            }
        }
    })
    .await
    .unwrap();
}

async fn check_peer_close_reply(
    role: Role,
    limit: usize,
    close: Option<CloseFrame>,
    payload: &[u8],
    reset_close_write: bool,
) -> Result<(), Box<dyn Error>> {
    let (mut socket, mut peer, gate) = gated_connection(role, limit, PIPE_BYTES).await?;
    {
        let mut state = gate.borrow_mut();
        state.reset_next_write = reset_close_write;
        state.recorded_writes = Some(Vec::new());
    }

    peer.send(Frame::Close(close.clone())).await?;

    let received = socket.recv_text().await;
    let case = format!("{role:?}, close {close:?}, reset {reset_close_write}");
    let code = close.as_ref().map(|frame| u16::from(frame.code));
    assert_eq!(socket.peer_close_code(), code, "{case}");
    assert_close_reply(
        role,
        gate.borrow().recorded_writes.as_deref().unwrap_or_default(),
        payload,
        &case,
    );

    if reset_close_write {
        assert!(
            matches!(&received, Err(error) if is_io_error(error, io::ErrorKind::ConnectionReset)),
            "{case}: expected a connection reset for the failed close reply write, got {received:?}"
        );
        assert!(
            matches!(socket.recv_text().await, Err(WebSocketError::Closed)),
            "{case}"
        );
    } else {
        assert_eq!(received?, None, "{case}");
        assert_eq!(
            peer.next().await.transpose()?,
            Some(Frame::Close(close)),
            "{case}"
        );
    }

    let (_, receiver) = socket.split();
    assert_eq!(receiver.peer_close_code(), code, "{case}");

    Ok(())
}

fn assert_close_reply(role: Role, writes: &[Vec<u8>], payload: &[u8], case: &str) {
    assert_eq!(
        writes.len(),
        1,
        "{case}: expected one close reply write, got {writes:?}"
    );
    let reply = &writes[0];
    assert_eq!(reply[0], 0x88, "{case}");

    match role {
        Role::Server if payload.is_empty() => {
            assert_eq!(reply.as_slice(), [0x88, 0x00], "{case}");
        },
        Role::Server => {
            assert_eq!(reply.len(), 2 + payload.len(), "{case}");
            assert_eq!(usize::from(reply[1]), payload.len(), "{case}");
            assert_eq!(&reply[2..], payload, "{case}");
        },
        Role::Client => {
            assert_eq!(reply.len(), 6 + payload.len(), "{case}");
            assert_eq!(usize::from(reply[1]), 0x80 | payload.len(), "{case}");
            let decoded: Vec<_> = reply[6..]
                .iter()
                .zip(reply[2..6].iter().cycle())
                .map(|(&byte, &mask)| byte ^ mask)
                .collect();
            assert_eq!(decoded.as_slice(), payload, "{case}");
        },
    }
}
