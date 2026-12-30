//! Tests which bytes line inspectors see and how the client handles a callback panic.

use std::{num::NonZeroUsize, sync::mpsc};

use kelson_jsonrpc::{Connection, ConnectionError, Id, Line, Message, decode};
use serde_json::json;
use tokio::{
    io::{self, AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

use super::support::LIMIT;

#[test]
fn inspect_lines_keeps_bytes_and_captures_out_of_debug_output() {
    let secret = String::from("secret");
    let builder = Connection::builder().inspect_lines(move |_| assert!(!secret.is_empty()));
    assert!(format!("{builder:?}").contains("inspect_lines: true"));
    assert!(!format!("{builder:?}").contains("secret"));
    assert_eq!(format!("{:?}", Line::Sent(b"secret")), "Sent(..)");
    assert_eq!(format!("{:?}", Line::Received(b"secret")), "Received(..)");
}

#[tokio::test]
async fn a_panic_in_inspect_lines_ends_the_connection_task() {
    let client = Connection::builder()
        .inspect_lines(|_| panic!("callback failed"))
        .build_from_io(b"\n".as_slice(), io::sink())
        .unwrap();
    assert!(matches!(client.recv().await, Err(ConnectionError::Closed)));
    client.shutdown().await.unwrap_err();
}

#[tokio::test]
async fn inspect_lines_sees_bad_input_before_it_ends_the_connection() {
    let (record, lines) = mpsc::channel();
    let client = Connection::builder()
        .inspect_lines(move |line| {
            if let Line::Received(bytes) = line {
                record.send(bytes.to_vec()).unwrap();
            }
        })
        .build_from_io(b"secret\xff\r\n{}\n".as_slice(), io::sink())
        .unwrap();

    let error = client.recv().await.unwrap_err();
    assert_eq!(lines.try_recv().unwrap(), b"secret\xff\r");
    assert!(matches!(error, ConnectionError::Frame(_)));
    assert!(!format!("{error} {error:?}").contains("secret"));
    assert!(matches!(
        client.notify(&json!({"method": "again"})).await,
        Err(ConnectionError::Frame(_))
    ));
    client.shutdown().await.unwrap();
    assert!(lines.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn inspect_lines_sees_the_original_requests_and_the_automatic_refusal() {
    let (record, lines) = mpsc::channel();
    let (stream, mut peer) = io::duplex(512);
    let (reader, writer) = io::split(stream);
    let client = Connection::builder()
        .receive_buffer_capacity(NonZeroUsize::MIN)
        .inspect_lines(move |line| {
            let entry = match line {
                Line::Sent(bytes) => ("sent", bytes.to_vec()),
                Line::Received(bytes) => ("received", bytes.to_vec()),
            };

            record.send(entry).unwrap();
        })
        .build_from_io(reader, writer)
        .unwrap();
    let requests =
        [1, 2].map(|id| format!(" {{\"id\":{id}, \"method\":\"ask\",\"jsonrpc\":\"2.0\"}}\r"));
    for request in &requests {
        peer.write_all(request.as_bytes()).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
    }

    let mut reply = Vec::new();
    timeout(LIMIT, BufReader::new(peer).read_until(b'\n', &mut reply))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply.pop(), Some(b'\n'));
    assert!(
        matches!(decode(&reply).unwrap(), Message::Failure { id, error }
        if id == Id::Number(2.into()) && error.code == 8)
    );
    for request in requests {
        assert_eq!(
            lines.try_recv().unwrap(),
            ("received", request.into_bytes())
        );
    }

    assert_eq!(lines.try_recv().unwrap(), ("sent", reply));
    client.shutdown().await.unwrap();
    assert!(lines.try_recv().is_err());
}
