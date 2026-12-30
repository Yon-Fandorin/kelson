use std::{
    future,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
    middleware::{self, Next},
    routing::get,
};
use futures_util::{SinkExt, StreamExt};
use kelson_http::{
    Http,
    lifecycle::{DrainOutcome, Lifecycle, Phase, Shutdown, SystemClock},
    websocket::Upgrade,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch},
};
use tokio_tungstenite::{
    client_async,
    tungstenite::{Message as Frame, protocol::frame::coding::CloseCode},
};

use super::support::{connect, exchange, routes, serve, within};

#[tokio::test]
async fn shutdown_waits_for_the_socket_and_the_callback_closes_with_1001() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let address = serve(routes(), lifecycle.handle()).await;
    let mut client = connect(address, "/rpc").await;
    assert_eq!(exchange(&mut client, "ready").await, "ready");

    let stop = lifecycle.shutdown(
        &SystemClock,
        Shutdown::new(Duration::ZERO, Duration::from_secs(10)),
    );
    tokio::pin!(stop);
    let close = async {
        loop {
            tokio::select! {
                outcome = &mut stop => panic!("drained before the socket closed: {outcome:?}"),
                frame = client.next() => match frame.unwrap().unwrap() {
                    Frame::Close(frame) => break frame.unwrap(),
                    _ => continue,
                },
            }
        }
    };

    let close = within("the close frame", close).await;
    assert_eq!(close.code, CloseCode::Away);
    // The callback is still waiting for the close answer, so admission holds.
    assert!(futures_util::poll!(&mut stop).is_pending());

    // Flush the answer that tungstenite queued when it read the close.
    client.flush().await.unwrap();
    assert_eq!(
        within("the drain", stop).await.unwrap(),
        DrainOutcome::Drained
    );
}

#[tokio::test]
async fn a_connection_cancelled_before_the_callback_starts_never_calls_it() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::clone(&calls);
    let routes = Router::new().route(
        "/rpc",
        get(move |upgrade: Upgrade| {
            let entered = Arc::clone(&entered);

            async move {
                upgrade.on_upgrade(move |_, _| {
                    // The callback counts the call before it returns its future.
                    entered.fetch_add(1, Ordering::SeqCst);

                    async {}
                })
            }
        }),
    );

    // A layer outside the router reports the 101 response and holds it until the
    // test releases it. By then the request permit is gone and only the
    // connection permit remains.
    let (ready, mut responded) = mpsc::unbounded_channel();
    let (release, held) = watch::channel(false);
    let router = Http::new(routes)
        .into_router(lifecycle.handle())
        .layer(middleware::from_fn(
            move |request: Request<Body>, next: Next| {
                let ready = ready.clone();
                let mut held = held.clone();

                async move {
                    let response = next.run(request).await;
                    ready.send(response.status()).unwrap();
                    let _ = held.wait_for(|released| *released).await;

                    response
                }
            },
        ));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let handshake = tokio::spawn(async move {
        let stream = TcpStream::connect(address).await.unwrap();

        client_async(format!("ws://{address}/rpc"), stream).await
    });

    assert_eq!(
        within("the upgrade response", responded.recv()).await,
        Some(StatusCode::SWITCHING_PROTOCOLS)
    );
    let outcome = lifecycle
        .shutdown(&SystemClock, Shutdown::new(Duration::ZERO, Duration::ZERO))
        .await
        .unwrap();
    assert!(matches!(outcome, DrainOutcome::TimedOut { .. }));
    release.send(true).unwrap();

    let (mut client, _) = within("the client", handshake).await.unwrap().unwrap();
    // The cancelled connection ends without a callback.
    within("the connection to end", async {
        while let Some(Ok(_)) = client.next().await {}
    })
    .await;

    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_upgrade_succeeds_during_the_shutdown_delay() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let handle = lifecycle.handle();
    let address = serve(routes(), handle.clone()).await;

    // One poll starts the delay, and the test never waits it out.
    let stop = lifecycle.shutdown(
        &SystemClock,
        Shutdown::new(Duration::from_secs(60), Duration::from_secs(10)),
    );
    tokio::pin!(stop);
    assert!(futures_util::poll!(&mut stop).is_pending());
    assert_eq!(handle.phase(), Phase::Draining);

    // `connect` checks for the 101.
    let mut client = connect(address, "/rpc").await;
    assert_eq!(exchange(&mut client, "ready").await, "ready");
}

#[tokio::test]
async fn a_drain_timeout_drops_a_running_callback() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let (started, mut started_rx) = mpsc::unbounded_channel();
    let routes = Router::new().route(
        "/rpc",
        get(move |upgrade: Upgrade| {
            let started = started.clone();

            async move {
                upgrade.on_upgrade(move |_, _| async move {
                    // `dropped` ends when the callback and `_held` are dropped.
                    let (_held, dropped) = oneshot::channel::<()>();
                    started.send(dropped).unwrap();
                    future::pending::<()>().await;
                })
            }
        }),
    );

    let address = serve(routes, lifecycle.handle()).await;
    let _client = connect(address, "/rpc").await;
    // The callback has to be running: a connection that is cancelled earlier
    // never calls it.
    let dropped = within("the callback to start", started_rx.recv())
        .await
        .unwrap();

    let outcome = lifecycle
        .shutdown(&SystemClock, Shutdown::new(Duration::ZERO, Duration::ZERO))
        .await
        .unwrap();
    assert!(matches!(outcome, DrainOutcome::TimedOut { .. }));
    within("the callback to be dropped", dropped)
        .await
        .unwrap_err();
}
