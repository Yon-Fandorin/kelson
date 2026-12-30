//! Binds a listener before readiness and hands it to the service with `App::run_prepared`.

use std::{io, net::TcpListener};

use kelson::{
    App, RunError,
    http::{
        Http,
        axum::{self, Router},
    },
    lifecycle::Phase,
};
use tokio::sync::oneshot;

use crate::probe::Probe;

#[test]
fn preparation_binds_once_before_readiness() {
    for case in [
        "prepare-connect",
        "prepare-idle",
        "prepare-busy",
        "prepare-rebind",
    ] {
        Probe::start(case).finish(0);
    }
}

pub async fn prepared_listener(case: &str) {
    use tokio::net::{TcpListener as Listener, TcpStream};

    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let request = stop.clone();
    let busy = (case == "prepare-busy").then(|| TcpListener::bind("127.0.0.1:0").unwrap());
    let address = busy.as_ref().map_or_else(
        || "127.0.0.1:0".parse().unwrap(),
        |socket| socket.local_addr().unwrap(),
    );
    let connect = case == "prepare-connect";
    let rebind = case == "prepare-rebind";
    let (notify, bound) = oneshot::channel();
    let (send, observer) = oneshot::channel();
    let result = app
        .run_prepared(
            move |cx| async move {
                send.send(cx.lifecycle().clone()).unwrap();
                let binding = Listener::bind(address).await;
                assert_eq!(cx.lifecycle().phase(), Phase::Starting);
                let listener = binding?;
                let actual = listener.local_addr()?;
                assert_ne!(actual.port(), 0);
                notify.send(actual).unwrap();
                let client = if connect {
                    Some(TcpStream::connect(actual).await?)
                } else {
                    None
                };

                assert_eq!(cx.lifecycle().phase(), Phase::Starting);
                if rebind {
                    request.request_shutdown();
                }

                Ok((listener, actual, client))
            },
            move |cx, (listener, actual, client)| async move {
                assert!(!rebind, "ran despite a request before preparation returned");
                let handle = cx.lifecycle().clone();
                assert_eq!(handle.phase(), Phase::Ready);
                assert_eq!(listener.local_addr()?, actual);
                if let Some(client) = client {
                    // The connection queued before readiness must reach this listener.
                    assert_eq!(listener.accept().await?.1, client.local_addr()?);
                } else {
                    let service = Http::new(Router::new()).into_router(handle.clone());
                    stop.request_shutdown();
                    axum::serve(listener, service)
                        .with_graceful_shutdown(async move { handle.closed().await })
                        .await?;
                }

                Ok(())
            },
        )
        .await;

    assert_eq!(observer.await.unwrap().phase(), Phase::Stopped);
    if busy.is_some() {
        let Err(RunError::Task(error)) = result else {
            panic!("expected a bind failure: {result:?}");
        };

        assert_eq!(
            error.downcast::<io::Error>().unwrap().kind(),
            io::ErrorKind::AddrInUse
        );
    } else {
        result.unwrap();
        if rebind {
            TcpListener::bind(bound.await.unwrap()).unwrap();
        }
    }
}
