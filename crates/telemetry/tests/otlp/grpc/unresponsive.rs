//! Peers that accept a connection and then never answer.

use std::{
    fs,
    io::{self, ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
    time::Duration,
};

use tempfile::TempDir;

use crate::{command::probe_command, support};

#[test]
fn give_up_on_a_collector_that_never_answers_tls() {
    let mut open = Vec::new();
    let stderr = run_unresponsive("grpc-stalled-tls", "https", |mut stream, _| {
        let mut byte = [0];
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        stream.read_exact(&mut byte).unwrap();
        // A TLS handshake record starts with this byte.
        assert_eq!(byte, [0x16]);
        open.push(stream);
    });

    assert!(!open.is_empty());
    // One report for each signal.
    assert_eq!(
        stderr.matches("OTLP gRPC export failed").count(),
        3,
        "{stderr}"
    );
}

#[test]
fn leave_a_connection_that_stopped_answering() {
    let mut connections = 0;
    thread::scope(|scope| {
        run_unresponsive("grpc-dead-connection", "http", |mut stream, directory| {
            connections += 1;
            if connections > 1 {
                return;
            }

            let closed = directory.join("closed");
            scope.spawn(move || {
                // Open HTTP/2 with empty settings, then read everything and answer nothing,
                // as a connection does that a network dropped without closing it.
                stream.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0]).unwrap();
                let _ = io::copy(&mut stream, &mut io::sink());
                fs::write(closed, []).unwrap();
            });
        });
    });

    // Either a retry or the next batch must open a new connection.
    assert!(connections >= 2);
}

fn run_unresponsive(case: &str, scheme: &str, mut accept: impl FnMut(TcpStream, &Path)) -> String {
    let dir = TempDir::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("{scheme}://{}", listener.local_addr().unwrap());
    fs::write(dir.path().join("origin"), origin).unwrap();

    support::run(
        &mut probe_command(case),
        dir.path(),
        case,
        || match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                accept(stream, dir.path());

                true
            },
            Err(error) if error.kind() == ErrorKind::WouldBlock => false,
            Err(error) => panic!("accept failed: {error}"),
        },
    )
}
