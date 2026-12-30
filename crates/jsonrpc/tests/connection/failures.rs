//! Tests how the client reports disconnections and transport errors to callers.

use std::{
    future::ready,
    pin::{Pin, pin},
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

#[cfg(feature = "websocket")]
use kelson_jsonrpc::websocket::{Connector, WebSocket, WebSocketError};
use kelson_jsonrpc::{
    Connection, ConnectionError, FrameError, Incoming, NdjsonReader, NdjsonWriter,
    error::{CodedError, Kind},
};
use serde_json::{Value, json};
use tokio::{
    io::{self, AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf},
    sync::mpsc::{UnboundedSender, unbounded_channel},
    time::timeout,
};

use super::support::{LIMIT, call_of, pair, request, succeed};

#[tokio::test]
async fn disconnect_and_malformed_frames_wake_waiters() {
    timeout(LIMIT, async {
        for malformed in [false, true] {
            let (stream, mut peer) = io::duplex(1024);
            let (reader, writer) = io::split(stream);
            let client = Connection::from_io(reader, writer).unwrap();
            let disconnect = async move {
                if malformed {
                    peer.write_all(b"bad\n").await.unwrap();
                }

                drop(peer);
            };

            let (result, ()) = tokio::join!(client.call::<Value>("read", ()), disconnect);

            for result in [result, client.call::<Value>("again", ()).await] {
                let error = result.unwrap_err();
                assert_eq!(error.is_transient(), !malformed, "{error:?}");
                if malformed {
                    assert!(matches!(error, ConnectionError::Frame(_)), "{error:?}");
                    assert_eq!(error.kind(), Kind::Internal);
                } else {
                    assert!(matches!(error, ConnectionError::Closed), "{error:?}");
                    assert_eq!(error.kind(), Kind::Unavailable);
                }
            }

            client.shutdown().await.unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn disconnect_waiters_leave_queued_messages_for_recv() {
    timeout(LIMIT, async {
        let (stream, mut peer) = io::duplex(1024);
        let (reader, writer) = io::split(stream);
        let client = Connection::from_io(reader, writer).unwrap();
        let send = peer.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"ready\"}\nbad\n");
        let (first, second, sent) = tokio::join!(
            biased;
            client.on_disconnect(),
            client.on_disconnect(),
            send,
        );
        sent.unwrap();

        let late = client.on_disconnect().await;
        assert!(matches!(
            client.recv().await.unwrap(),
            Incoming::Notification { method, .. } if method == "ready"
        ));
        let error = client.recv().await.unwrap_err();
        assert!(matches!(error, ConnectionError::Frame(_)));

        for end in [first, second, late] {
            assert!(same_transport_error(end.error(), &error));
            assert_eq!(end.peer_close_code(), None);
        }
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn a_write_failure_keeps_the_replies_already_buffered() {
    timeout(LIMIT, async {
        let (reader, tx) = io::duplex(4096);
        let (rx, writer) = io::duplex(4096);
        let reader = SingleBatch {
            input: reader,
            delivered: false,
        };
        let client = Connection::from_io(reader, writer).unwrap();
        let mut peer_reader = NdjsonReader::new(rx);
        let mut peer_writer = NdjsonWriter::new(tx);

        let peer = async {
            let mut replies = Vec::new();
            for _ in 0..3 {
                let (id, method) = request(&mut peer_reader).await;
                replies.push((id, json!(format!("{method} reply"))));
            }

            // The driver does not run until this task yields. It then finds all three
            // replies, a broken writer and a queued notification.
            for (id, result) in replies {
                succeed(&mut peer_writer, id, result).await;
            }

            drop(peer_reader);

            client.notify(&json!({"method": "changed"})).await
        };

        let (first, second, third, notified) = tokio::join!(
            client.call::<Value>("first", ()),
            client.call::<Value>("second", ()),
            client.call::<Value>("third", ()),
            peer,
        );
        assert_eq!(first.unwrap(), json!("first reply"));
        assert_eq!(second.unwrap(), json!("second reply"));
        assert_eq!(third.unwrap(), json!("third reply"));

        let notified = notified.unwrap_err();
        let ConnectionError::Frame(failure) = &notified else {
            panic!("expected a transport error: {notified:?}");
        };

        let FrameError::Io(cause) = &**failure else {
            panic!("expected an I/O error: {failure:?}");
        };

        assert_eq!(cause.kind(), io::ErrorKind::BrokenPipe);

        let again = client
            .notify(&json!({"method": "again"}))
            .await
            .unwrap_err();
        assert!(
            matches!(&again, ConnectionError::Frame(later) if Arc::ptr_eq(failure, later)),
            "{again:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn an_ndjson_write_failure_is_recorded_before_waking_the_sender() {
    timeout(LIMIT, async {
        let (client, reader, writer) = pair(1024);
        drop(reader);
        check_write_failure(client, None, ready(()), |error| {
            matches!(error, ConnectionError::Frame(_))
        })
        .await;

        drop(writer);
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn an_ndjson_read_failure_is_recorded_before_waking_the_blocked_sender() {
    timeout(LIMIT, async {
        let (reader, mut tx) = io::duplex(64);
        let (mut rx, writer) = io::duplex(64);
        let client = Connection::from_io(reader, writer).unwrap();
        let bulk = Some(json!(["x".repeat(1024)]));

        let peer = async {
            // A single byte confirms the write has started and leaves the line blocked.
            let mut first_byte = [0];
            rx.read_exact(&mut first_byte).await.unwrap();
            tx.write_all(b"not json\n").await.unwrap();
        };

        check_write_failure(client, bulk, peer, |error| {
            matches!(error, ConnectionError::Frame(_))
        })
        .await;
    })
    .await
    .unwrap();
}

#[cfg(feature = "websocket")]
#[tokio::test(flavor = "current_thread")]
async fn a_websocket_write_failure_is_recorded_before_waking_the_sender() {
    timeout(LIMIT, async {
        let (reader, mut tx) = io::duplex(4096);
        let (rx, writer) = io::duplex(4096);
        let (socket, server) = tokio::join!(
            Connector::default().connect_stream(io::join(reader, writer), "ws://localhost/"),
            WebSocket::accept(io::join(rx, &mut tx), &[]),
        );
        let client = Connection::from_websocket(socket.unwrap()).unwrap();
        drop(server.unwrap());

        check_write_failure(client, None, ready(()), |error| {
            matches!(error, ConnectionError::WebSocket(_))
        })
        .await;

        drop(tx);
    })
    .await
    .unwrap();
}

async fn check_write_failure(
    client: Connection,
    params: Option<Value>,
    while_pending: impl Future<Output = ()>,
    is_transport_error: impl Fn(&ConnectionError) -> bool,
) {
    let client = Arc::new(client);
    let (observed, mut observations) = unbounded_channel();
    let waker = Waker::from(Arc::new(InspectWriteFailure {
        client: client.clone(),
        observed,
    }));
    let send = call_of("send", json!(params));
    let mut sent = pin!(client.notify(&send));
    assert!(
        sent.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );

    while_pending.await;
    let Poll::Ready(at_wake) = observations.recv().await.unwrap() else {
        panic!("expected an immediate failure during wake");
    };

    let at_wake = at_wake.unwrap_err();
    assert!(is_transport_error(&at_wake), "{at_wake:?}");

    for result in [sent.await, client.notify(&json!({"method": "again"})).await] {
        let error = result.unwrap_err();
        assert!(is_transport_error(&error), "{error:?}");
        assert!(
            same_transport_error(&at_wake, &error),
            "expected the same transport error as during wake"
        );
    }
}

fn same_transport_error(first: &ConnectionError, later: &ConnectionError) -> bool {
    match (first, later) {
        (ConnectionError::Frame(first), ConnectionError::Frame(later)) => Arc::ptr_eq(first, later),
        #[cfg(feature = "websocket")]
        (
            ConnectionError::WebSocket(WebSocketError::Io(first)),
            ConnectionError::WebSocket(WebSocketError::Io(later)),
        ) => Arc::ptr_eq(first, later),
        _ => false,
    }
}

struct InspectWriteFailure {
    client: Arc<Connection>,
    observed: UnboundedSender<Poll<Result<(), ConnectionError>>>,
}

impl Wake for InspectWriteFailure {
    fn wake(self: Arc<Self>) {
        let bad = call_of("bad", json!(false));
        let mut notify = pin!(self.client.notify(&bad));
        let result = notify
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        let _ = self.observed.send(result);
    }
}

// Input that fails the test if it is polled again after delivering bytes.
struct SingleBatch<R> {
    input: R,
    delivered: bool,
}

impl<R: AsyncRead + Unpin> AsyncRead for SingleBatch<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        assert!(!self.delivered, "input was polled after its batch");

        let filled = buf.filled().len();
        let result = Pin::new(&mut self.input).poll_read(cx, buf);
        self.delivered = buf.filled().len() > filled;

        result
    }
}
