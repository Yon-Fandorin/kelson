use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};

use axum::{
    Extension, Router,
    body::Body,
    extract::ConnectInfo,
    http::{HeaderValue, Request, header},
    routing::{get, post},
};
use kelson_error::testkit::assert_problem;
use kelson_http::{Destination, Http, LocalGate, Origin, lifecycle::Lifecycle};

use super::support::call;

#[tokio::test]
async fn local_checks_precede_probes_and_handlers() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let routes = Router::new().route(
        "/",
        post(move || {
            count.fetch_add(1, SeqCst);

            async {}
        }),
    );
    let checks = Arc::clone(&calls);
    let router = Http::new(routes)
        .local_only()
        .ready_when(move || {
            checks.fetch_add(1, SeqCst);

            true
        })
        .into_router(lifecycle.handle());
    let gate = LocalGate::new("127.0.0.1:8080".parse().unwrap()).unwrap();
    let peer = ConnectInfo("127.0.0.1:50500".parse::<SocketAddr>().unwrap());

    for (missing, incomplete) in [
        ("gate", router.clone().layer(Extension(peer))),
        ("peer", router.clone().layer(Extension(gate.clone()))),
    ] {
        let response = call(&incomplete, local_request()).await;
        assert_eq!(response.status(), 403, "without the {missing}");
    }

    let remote_peer = ConnectInfo("192.0.2.1:50100".parse::<SocketAddr>().unwrap());
    let remote = router
        .clone()
        .layer(Extension(gate.clone()))
        .layer(Extension(remote_peer));
    let response = call(&remote, local_request()).await;
    assert_eq!(response.status(), 403);

    let service = router.layer(Extension(gate)).layer(Extension(peer));
    let mut foreign = local_request();
    let other = HeaderValue::from_static("http://other.example");
    foreign.headers_mut().insert(header::ORIGIN, other);

    let probe = Request::get("/health/ready")
        .header(header::HOST, "127.0.0.1:8080")
        .header("sec-fetch-site", "cross-site")
        .body(Body::empty())
        .unwrap();
    for (case, rejected) in [
        ("request of another origin", foreign),
        ("probe from another site", probe),
    ] {
        let response = call(&service, rejected).await;
        assert_eq!(response.status(), 403, "{case}");
        assert_problem(&response, "kelson.permission_denied");
    }

    assert_eq!(calls.load(SeqCst), 0);

    // A client such as `curl` sends no Origin or fetch metadata.
    let probe = Request::get("/health/live")
        .header(header::HOST, "127.0.0.1:8080")
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&service, probe).await.status(), 200);

    let accepted = call(&service, local_request()).await;
    assert_eq!(accepted.status(), 200);
    assert_eq!(calls.load(SeqCst), 1);
}

#[tokio::test]
async fn an_accepted_request_says_which_address_it_named() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route("/", get(destination));
    let app: Origin = "https://app.example.org".parse().unwrap();
    let gate = LocalGate::new("127.0.0.1:8080".parse().unwrap())
        .unwrap()
        .proxied_origins([app]);
    let service = Http::new(routes)
        .local_only()
        .into_router(lifecycle.handle())
        .layer(Extension(gate))
        .layer(Extension(ConnectInfo(
            "127.0.0.1:50500".parse::<SocketAddr>().unwrap(),
        )));

    for (host, expected) in [
        ("127.0.0.1:8080", "listener http://127.0.0.1:8080"),
        ("localhost:8080", "listener http://localhost:8080"),
        ("app.example.org", "proxied https://app.example.org"),
    ] {
        let request = Request::get("/")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        let response = call(&service, request).await;
        assert_eq!(response.status(), 200, "{host}");
        assert_eq!(response.body(), expected, "{host}");
    }
}

async fn destination(Extension(destination): Extension<Destination>) -> String {
    match destination {
        Destination::Listener(origin) => format!("listener {origin}"),
        Destination::Proxied(origin) => format!("proxied {origin}"),
    }
}

fn local_request() -> Request<Body> {
    Request::post("/")
        .header(header::HOST, "127.0.0.1:8080")
        .header(header::ORIGIN, "http://127.0.0.1:8080")
        .body(Body::empty())
        .unwrap()
}
