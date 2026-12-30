//! Checks connection and builder traits, child status and runtime requirements.

use std::panic::UnwindSafe;

use kelson_jsonrpc::{Connection, ConnectionBuilder};
use tokio::io;

// An application shares the connection between tasks and may hold it across `catch_unwind`.
#[test]
fn the_client_and_its_builder_are_send_sync_and_unwind_safe() {
    fn check<T: Send + Sync + UnwindSafe>() {}
    check::<Connection>();
    check::<ConnectionBuilder>();
}

#[tokio::test]
async fn report_no_status_without_a_child() {
    let (local, _remote) = io::duplex(64);
    let (reader, writer) = io::split(local);
    let client = Connection::from_io(reader, writer).unwrap();

    #[cfg(feature = "ipc")]
    assert_eq!(client.wait_child().await.unwrap(), None);
    assert_eq!(client.shutdown().await.unwrap(), None);
}

#[test]
fn handing_off_streams_without_a_runtime_returns_an_error() {
    let error = Connection::from_io(io::empty(), io::sink()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other, "{error}");
}

#[cfg(feature = "websocket")]
#[test]
fn handing_off_an_upgraded_socket_without_a_runtime_returns_an_error() {
    use kelson_jsonrpc::websocket::{Connector, WebSocket};
    use tokio::runtime::Builder;

    let runtime = Builder::new_current_thread().build().unwrap();
    let (socket, peer) = runtime.block_on(async {
        let (a, b) = io::duplex(4096);
        tokio::join!(
            Connector::default().connect_stream(a, "ws://localhost/"),
            WebSocket::accept(b, &[])
        )
    });
    let _peer = peer.unwrap();
    let error = Connection::from_websocket(socket.unwrap()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other, "{error}");
}
