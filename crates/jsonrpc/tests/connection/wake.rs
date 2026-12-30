//! Checks that inspecting the client during wakeup or error cleanup cannot deadlock.

use std::{
    pin::{Pin, pin},
    sync::{Arc, Weak, mpsc},
    task::{Context, Poll, Wake, Waker},
    thread,
};

use kelson_jsonrpc::{Connection, ConnectionError, extension};
use serde_json::{Value, json};
use tokio::{
    io::{self, AsyncRead, ReadBuf},
    runtime::Builder,
    sync::Notify,
};

use super::support::{LIMIT, pair, request, succeed};

#[test]
fn the_client_can_be_inspected_while_a_reply_wakes_the_caller() {
    finishes_without_deadlock(|| check_caller_wake(Finish::Reply));
}

#[test]
fn the_client_can_be_inspected_while_a_disconnect_wakes_the_caller() {
    finishes_without_deadlock(|| check_caller_wake(Finish::Disconnect));
}

#[test]
fn the_client_can_be_inspected_while_a_discarded_error_drops() {
    finishes_without_deadlock(check_repeated_close);
}

#[derive(Debug)]
struct InspectClient {
    client: Connection,
    inspected: Notify,
}

impl Wake for InspectClient {
    // `Debug` takes the routes lock, so waking under that lock would deadlock here.
    fn wake(self: Arc<Self>) {
        let _ = format!("{:?}", self.client);
        self.inspected.notify_one();
    }
}

fn finishes_without_deadlock<F>(scenario: impl FnOnce() -> F + Send + 'static)
where
    F: Future<Output = ()>,
{
    // A lock cycle would stall the runtime's own timeout.
    let (done, finished) = mpsc::channel();
    let worker = thread::spawn(move || {
        let runtime = Builder::new_current_thread().build().unwrap();
        runtime.block_on(scenario());
        done.send(()).unwrap();
    });

    finished.recv_timeout(LIMIT).unwrap();
    worker.join().unwrap();
}

#[derive(Clone, Copy)]
enum Finish {
    Reply,
    Disconnect,
}

async fn check_caller_wake(finish: Finish) {
    let (client, mut reader, mut writer) = pair(1024);
    let caller = Arc::new(InspectClient {
        client,
        inspected: Notify::new(),
    });
    let waker = Waker::from(caller.clone());
    let mut call = pin!(caller.client.call::<Value>("read", ()));
    assert!(
        call.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );

    let (id, _) = request(&mut reader).await;
    match finish {
        Finish::Reply => succeed(&mut writer, id, json!(42)).await,
        Finish::Disconnect => drop(writer),
    }

    caller.inspected.notified().await;

    match finish {
        Finish::Reply => assert_eq!(call.await.unwrap(), 42),
        Finish::Disconnect => assert!(matches!(call.await, Err(ConnectionError::Closed))),
    }
}

async fn check_repeated_close() {
    let caller = Arc::new_cyclic(|weak| InspectClient {
        client: Connection::from_io(FailingReader(weak.clone()), io::sink()).unwrap(),
        inspected: Notify::new(),
    });
    assert!(matches!(
        caller.client.recv().await,
        Err(ConnectionError::Closed)
    ));

    // A panicking driver also closes the channel. Join it and check that
    // dropping the discarded error woke the observer.
    let caller = Arc::try_unwrap(caller).unwrap();
    caller.client.shutdown().await.unwrap();
    caller.inspected.notified().await;
}

struct FailingReader(Weak<InspectClient>);

impl AsyncRead for FailingReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let caller = self.0.upgrade().unwrap();

        // Cancelling resume closes the connection before the driver
        // reports the read error from this same poll.
        {
            let mut resume = pin!(caller.client.resume("saved", extension::initialize()));
            assert!(resume.as_mut().poll(cx).is_pending());
        }

        Poll::Ready(Err(io::Error::other(ReadFailure(caller))))
    }
}

#[derive(Debug, thiserror::Error)]
#[error("read failed")]
struct ReadFailure(Arc<InspectClient>);

impl Drop for ReadFailure {
    fn drop(&mut self) {
        self.0.wake_by_ref();
    }
}
