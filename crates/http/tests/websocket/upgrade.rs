use std::{net::SocketAddr, time::Duration};

use axum::{
    Extension, Router,
    body::{Body, Bytes, to_bytes},
    http::{Method, Request, StatusCode, Version, header},
    response::Response,
    routing::{any, get},
};
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{
    Http, LocalGate,
    lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock},
    websocket::Upgrade,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
};
use tokio_tungstenite::{
    client_async,
    tungstenite::{self, client::IntoClientRequest},
};
use tower::ServiceExt;

use super::support::{connect, echo, routes, serve, within};

#[tokio::test]
async fn a_local_listener_refuses_upgrades_from_pages_of_other_origins() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = Http::new(routes())
        .local_only()
        .into_router(lifecycle.handle())
        .layer(Extension(LocalGate::new(address).unwrap()))
        .into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let url = format!("ws://{address}/rpc");

    // A browser names the page that opens the socket in Origin.
    for (name, value) in [
        ("origin", "http://other.example"),
        ("origin", "null"),
        ("sec-fetch-site", "cross-site"),
    ] {
        let mut request = url.as_str().into_client_request().unwrap();
        request.headers_mut().insert(name, value.parse().unwrap());
        let stream = TcpStream::connect(address).await.unwrap();
        let answer = within("the refusal", client_async(request, stream)).await;
        let Err(tungstenite::Error::Http(response)) = answer else {
            panic!("the upgrade with {name}: {value} should fail: {answer:?}");
        };

        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{name}: {value}");
    }

    // A program such as a native client sends no Origin.
    connect(address, "/rpc").await;

    let mut request = url.into_client_request().unwrap();
    let origin = format!("http://{address}").parse().unwrap();
    request.headers_mut().insert(header::ORIGIN, origin);
    let stream = TcpStream::connect(address).await.unwrap();
    let (_, response) = within("the upgrade", client_async(request, stream))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
}

#[tokio::test]
async fn closing_admission_before_the_upgrade_answers_503() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let (entered, mut entered_rx) = mpsc::channel::<oneshot::Sender<()>>(1);
    let (called, mut called_rx) = mpsc::unbounded_channel::<()>();
    let routes = Router::new().route(
        "/rpc",
        get(move |upgrade: Upgrade| {
            let entered = entered.clone();
            let called = called.clone();

            async move {
                // Hold the request here, as authentication might.
                let (resume, wait) = oneshot::channel();
                entered.send(resume).await.unwrap();
                wait.await.unwrap();

                upgrade.on_upgrade(move |_, _| async move {
                    called.send(()).unwrap();
                })
            }
        }),
    );
    let address = serve(routes, lifecycle.handle()).await;
    let handshake = tokio::spawn(async move {
        let stream = TcpStream::connect(address).await.unwrap();

        client_async(format!("ws://{address}/rpc"), stream).await
    });
    let resume = within("the handler", entered_rx.recv()).await.unwrap();

    let stop = lifecycle.shutdown(
        &SystemClock,
        Shutdown::new(Duration::ZERO, Duration::from_secs(10)),
    );
    tokio::pin!(stop);
    assert!(futures_util::poll!(&mut stop).is_pending());
    resume.send(()).unwrap();

    let answer = within("the upgrade response", handshake).await.unwrap();
    let Err(tungstenite::Error::Http(response)) = answer else {
        panic!("the upgrade should fail");
    };

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[header::RETRY_AFTER], "1");
    assert_eq!(
        within("the drain", stop).await.unwrap(),
        DrainOutcome::Drained
    );
    assert!(called_rx.try_recv().is_err());
}

#[tokio::test]
async fn the_lifecycle_check_precedes_the_query_and_handshake_checks() {
    for uri in ["/rpc", "/rpc?token=secret"] {
        let response = rejection(&routes(), upgrade_request(uri)).await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_problem(&response, builtin::INTERNAL);
    }

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let route = any(|upgrade: Upgrade| async move { upgrade.on_upgrade(echo) });
    let router = Http::new(Router::new().route("/rpc", route)).into_router(lifecycle.handle());
    for request in [
        upgrade_request("/rpc?token=secret"),
        Request::post("/rpc?")
            .version(Version::HTTP_10)
            .body(Body::empty())
            .unwrap(),
    ] {
        let response = rejection(&router, request).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_problem(&response, "kelson.permission_denied");
    }

    for (method, version, status) in [
        (Method::CONNECT, Version::HTTP_2, StatusCode::BAD_REQUEST),
        (Method::POST, Version::HTTP_10, StatusCode::BAD_REQUEST),
        (
            Method::POST,
            Version::HTTP_11,
            StatusCode::METHOD_NOT_ALLOWED,
        ),
        (Method::GET, Version::HTTP_11, StatusCode::BAD_REQUEST),
    ] {
        let request = Request::builder()
            .method(method)
            .uri("/rpc")
            .version(version)
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .body(Body::empty())
            .unwrap();
        let response = rejection(&router, request).await;
        assert_eq!(response.status(), status);
        assert_problem(&response, builtin::INVALID_REQUEST);
        if status == StatusCode::METHOD_NOT_ALLOWED {
            assert_eq!(response.headers()[header::ALLOW], "GET");
        }
    }

    // Once admission closes, Http rejects the request before extraction.
    let _drain = lifecycle.quiesce();
    let response = rejection(&router, upgrade_request("/rpc?token=secret")).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[header::RETRY_AFTER], "1");
    assert_problem(&response, builtin::DRAINING);
}

#[tokio::test]
async fn handshake_headers_are_checked_before_the_server_upgrade() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());
    let response = rejection(&router, upgrade_request("/rpc")).await;
    assert_eq!(response.status(), StatusCode::UPGRADE_REQUIRED);
    assert!(response.body().is_empty(), "{:?}", response.body());

    let mut request = upgrade_request("/rpc");
    request
        .headers_mut()
        .insert(header::CONNECTION, "xupgrade".parse().unwrap());
    let response = rejection(&router, request).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_problem(&response, builtin::INVALID_REQUEST);
}

fn upgrade_request(path: &str) -> Request<Body> {
    format!("ws://localhost{path}")
        .into_client_request()
        .unwrap()
        .map(|()| Body::empty())
}

async fn rejection(router: &Router, request: Request<Body>) -> Response<Bytes> {
    let response = router.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();

    Response::from_parts(parts, to_bytes(body, 65536).await.unwrap())
}
