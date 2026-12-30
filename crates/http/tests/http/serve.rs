use std::{io, net::SocketAddr, time::Duration};

use axum::{
    Extension, Router,
    extract::{ConnectInfo, Request},
    middleware::{Next, from_fn},
    routing::get,
    serve::ListenerExt,
};
use kelson_http::{Destination, Http, LocalGate, lifecycle::Lifecycle, tokio};
use tokio::{net::TcpListener, time};
use tower_http::cors::CorsLayer;

use super::{
    support::{close_admission_and_await_serve, get_raw, get_raw_for, start},
    tcp::{expect_eof, open, probe},
};

#[tokio::test]
async fn serve_preserves_bind_error_kind_and_includes_address() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind a loopback listener");
    let address = listener.local_addr().expect("read the bound address");
    let bind_error_kind = TcpListener::bind(address)
        .await
        .expect_err("binding an occupied address should fail")
        .kind();

    let lifecycle = Lifecycle::new();
    let service = Http::new(Router::new());
    let result = service.serve(address, lifecycle.handle());
    let error = time::timeout(Duration::from_secs(2), result)
        .await
        .expect("serve should return before the timeout")
        .expect_err("serve should fail to bind an occupied address");

    assert_eq!(error.kind(), bind_error_kind);
    assert!(
        error.to_string().contains(&address.to_string()),
        "bind error should include {address}: {error}"
    );
}

#[tokio::test]
async fn serve_with_listener_applies_the_router_defaults_and_stops_when_admission_closes() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route("/", get(peer_address));
    let (address, server) = start(Http::new(routes), lifecycle.handle()).await;

    let (peer, response) = get_raw(address, "/", "").await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("\r\nx-request-id: "), "{response}");
    assert!(response.ends_with(&peer.to_string()), "{response}");
    let (_, probe) = get_raw(address, "/health/ready", "").await;
    assert!(probe.starts_with("HTTP/1.1 200"), "{probe}");
    assert!(!server.is_finished());

    close_admission_and_await_serve(lifecycle, server).await;
}

#[tokio::test]
async fn an_open_connection_still_observes_shutdown_after_the_server_is_dropped() {
    let lifecycle = Lifecycle::new();
    let http = Http::new(Router::new()).header_read_timeout(None);
    let (mut client, server) = open(http, &lifecycle, b"").await;
    probe(&mut client).await;
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());

    probe(&mut client).await;
    let _drain = lifecycle.quiesce();
    expect_eof(&mut client).await;
}

#[tokio::test]
async fn a_layer_sees_the_gate_and_peer_before_local_checks() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let inspect = from_fn(
        |Extension(gate): Extension<LocalGate>,
         ConnectInfo(peer): ConnectInfo<SocketAddr>,
         request: Request,
         _: Next| async move {
            assert!(gate.check(peer, &request).is_err());

            peer.to_string()
        },
    );

    let service = Http::new(Router::new()).layer(inspect).local_only();
    let (address, server) = start(service, lifecycle.handle()).await;

    let (peer, response) = get_raw_for(address, "other.example", "/", "").await;
    assert!(response.ends_with(&peer.to_string()), "{response}");
    close_admission_and_await_serve(lifecycle, server).await;
}

#[tokio::test]
async fn a_wrapped_listener_supplies_the_peer_without_local_checks() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let listener = listener.tap_io(move |stream| assert_eq!(stream.local_addr().unwrap(), address));
    let routes = Router::new().route("/", get(peer_address));
    let service = Http::new(routes).layer(CorsLayer::permissive());
    let server = tokio::spawn(service.serve_with_listener(listener, lifecycle.handle()));

    let (peer, response) = get_raw(address, "/", "Origin: https://app.example.org\r\n").await;
    assert!(
        response.contains("\r\naccess-control-allow-origin: *\r\n"),
        "{response}"
    );
    assert!(response.ends_with(&peer.to_string()), "{response}");

    close_admission_and_await_serve(lifecycle, server).await;
}

#[tokio::test]
async fn local_service_rejects_wildcard_listeners_before_binding() {
    // The port is taken, so binding before the check would fail differently.
    let occupied = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let lifecycle = Lifecycle::new();
    for service in [
        Http::new(Router::new()).local_only(),
        // Proxied origins turn the check on too, also an empty list of them.
        Http::new(Router::new()).proxied_origins([]),
    ] {
        let result = service.serve(occupied.local_addr().unwrap(), lifecycle.handle());

        let error = time::timeout(Duration::from_secs(2), result)
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}

#[tokio::test]
async fn a_local_service_rejects_an_already_bound_wildcard_listener() {
    let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let lifecycle = Lifecycle::new();
    let service = Http::new(Router::new()).local_only();
    let result = service.serve_with_listener(listener, lifecycle.handle());
    let error = time::timeout(Duration::from_secs(2), result)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[tokio::test]
async fn serve_with_listener_accepts_the_proxied_origins_beside_the_listener() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        get(
            |Extension(destination): Extension<Destination>| async move {
                destination.origin().to_string()
            },
        ),
    );

    let service = Http::new(routes)
        .proxied_origins(["https://app.example.org".parse().unwrap()])
        .proxied_origins(["http://lan.example.org:9000".parse().unwrap()]);
    let (address, server) = start(service, lifecycle.handle()).await;

    for (host, named) in [
        ("app.example.org", "https://app.example.org".to_owned()),
        ("lan.example.org", "http://lan.example.org:9000".to_owned()),
        (&address.to_string(), format!("http://{address}")),
    ] {
        let (_, response) = get_raw_for(address, host, "/", "").await;
        assert!(response.starts_with("HTTP/1.1 200"), "{host}: {response}");
        assert!(response.ends_with(&named), "{host}: {response}");
    }

    let (_, response) = get_raw_for(address, "other.example.org", "/", "").await;
    assert!(response.starts_with("HTTP/1.1 403"), "{response}");

    close_admission_and_await_serve(lifecycle, server).await;
}

#[tokio::test]
async fn serve_with_listener_checks_local_requests_against_the_bound_address() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route("/", get(|| async { "ok" }));
    let service = Http::new(routes).local_only();
    let (address, server) = start(service, lifecycle.handle()).await;

    let (_, own) = get_raw(address, "/", &format!("Origin: http://{address}\r\n")).await;
    assert!(own.starts_with("HTTP/1.1 200"), "{own}");
    let (_, other) = get_raw(address, "/", "Origin: https://other.example\r\n").await;
    assert!(other.starts_with("HTTP/1.1 403"), "{other}");

    close_admission_and_await_serve(lifecycle, server).await;
}

#[tokio::test]
async fn serve_builds_the_local_gate_after_binding_port_zero() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    // A gate rejects port 0, so `serve` has to build it from the bound address.
    let any_port = "127.0.0.1:0".parse().unwrap();
    let service = Http::new(Router::new()).local_only();
    let mut server = Box::pin(service.serve(any_port, lifecycle.handle()));
    let early = futures_util::poll!(&mut server);
    assert!(early.is_pending(), "serve ended on port 0: {early:?}");

    close_admission_and_await_serve(lifecycle, tokio::spawn(server)).await;
}

async fn peer_address(ConnectInfo(peer): ConnectInfo<SocketAddr>) -> String {
    peer.to_string()
}
