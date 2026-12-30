//! How a connection ends when the executor owns its driver.

use std::{panic::UnwindSafe, pin::pin, time::Duration};

use futures_util::poll;
#[cfg(feature = "websocket")]
use tokio::sync::mpsc;
use tokio::{io, time::timeout};

use super::super::{Limits, Session};
use crate::{ConnectionError, NdjsonReader};

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn the_connection_is_send_sync_and_unwind_safe() {
    fn check<T: Send + Sync + UnwindSafe>() {}
    check::<Session>();
}

#[tokio::test]
async fn a_driver_dropped_before_it_runs_ends_the_connection() {
    timeout(LIMIT, async {
        let (connection, driver, mut peer) = detached();
        drop(driver);

        // EOF shows that the transport is gone with the driver.
        assert!(matches!(peer.recv().await, Ok(None)));
        let received = connection.recv().await;
        assert!(
            matches!(received, Err(ConnectionError::Closed)),
            "{received:?}"
        );
        assert!(connection.shutdown().await.unwrap().is_none());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn shutdown_waits_until_the_driver_releases_the_transport() {
    timeout(LIMIT, async {
        let (connection, driver, mut peer) = detached();
        let mut driver = pin!(driver);
        let mut shutdown = pin!(connection.shutdown());
        assert!(poll!(shutdown.as_mut()).is_pending());

        // The driver stays in place after it has ended, as in an executor that keeps the future
        // of a finished task.
        driver.as_mut().await;

        assert!(shutdown.await.unwrap().is_none());
        assert!(matches!(peer.recv().await, Ok(None)));
    })
    .await
    .unwrap();
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn dropping_the_driver_fails_a_pending_close_with() {
    let (request, mut closing) = mpsc::channel(1);
    let (mut session, driver) = Session::detached(Limits::default(), move |driver| async move {
        let _driver = driver;
        let _ = closing.recv().await;
    });
    session.close_request = Some(request);
    let mut close = pin!(session.close_with(1000, "done"));
    assert!(poll!(close.as_mut()).is_pending());
    drop(driver);

    assert!(matches!(
        timeout(LIMIT, close).await.unwrap(),
        Err(ConnectionError::Closed)
    ));
}

// Returns a connection, the future of its driver and the reading end of its peer.
fn detached() -> (
    Session,
    impl Future<Output = ()>,
    NdjsonReader<io::DuplexStream>,
) {
    let (local, remote) = io::duplex(1024);
    let (reader, writer) = io::split(local);
    let (connection, driver) = Session::detached(Limits::default(), move |driver| {
        driver.ndjson(reader, writer, false, Default::default())
    });

    (connection, driver, NdjsonReader::new(remote))
}
