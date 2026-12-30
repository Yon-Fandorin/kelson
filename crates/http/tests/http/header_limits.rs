use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderValue, Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use kelson_error::{Error, Kind, builtin};
use kelson_http::{
    Http,
    i18n::{Language, Languages},
    lifecycle::{Handle, Lifecycle},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::timeout,
};

use super::{
    headers::{
        FILLED_HEADER_PREFIX, HEADER_MAP_CAPACITY, NEARLY_FULL_NAMES, ORIGINAL_BODY,
        assert_known_request_id, assert_saturation_problem, fill_headers, filled_name,
        limit_headers,
    },
    support::call,
};

// Header name limit for a response that keeps its body and needs no language headers.
const RESPONSE_NAME_LIMIT: usize = 6_549;

#[tokio::test]
async fn saturated_request_headers_skip_the_handler() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = Arc::clone(&calls);
    let routes = Router::new().route(
        "/",
        get(move || async move {
            handler_calls.fetch_add(1, Ordering::Relaxed);

            ORIGINAL_BODY
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let mut request = Request::get("/").body(Body::empty()).unwrap();
    fill_headers(request.headers_mut());

    let response = call(&router, request).await;
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_saturation_problem(&response);
    assert_eq!(response.headers().get_all("x-request-id").iter().count(), 1);
    let id = response.headers()["x-request-id"].as_bytes();
    assert_eq!(id.len(), 32);
    assert!(id.iter().all(u8::is_ascii_hexdigit));
}

#[tokio::test]
async fn saturated_response_headers_replace_the_response() {
    let mut prepared = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, ORIGINAL_BODY.len().to_string())
        .body(Bytes::from_static(ORIGINAL_BODY.as_bytes()))
        .unwrap();
    fill_headers(prepared.headers_mut());
    let prepared = Arc::new(prepared);

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = Arc::clone(&calls);
    let routes = Router::new().route(
        "/",
        get(move || async move {
            handler_calls.fetch_add(1, Ordering::Relaxed);

            prepared.as_ref().clone().map(Body::from)
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let request = Request::get("/")
        .header("x-request-id", "known-id")
        .body(Body::empty())
        .unwrap();

    let response = call(&router, request).await;
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_saturation_problem(&response);
    assert_known_request_id(&response);
}

#[tokio::test]
async fn method_fallback_accepts_the_safe_limit() {
    let mut prepared = original_response();
    let headers = prepared.headers_mut();
    *headers = limit_headers(HEADER_MAP_CAPACITY, RESPONSE_NAME_LIMIT);
    headers.append(filled_name(0), HeaderValue::from_static("filled"));
    assert!(headers.len() > headers.keys_len());

    let response = call_prepared(prepared).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.body(), format!("{ORIGINAL_BODY:32}").as_bytes());
    assert_known_request_id(&response);
    let vary = response.headers().get(header::VARY);
    if cfg!(feature = "compression") {
        assert!(
            vary.unwrap()
                .as_bytes()
                .eq_ignore_ascii_case(b"Accept-Encoding")
        );
    } else {
        assert!(vary.is_none());
    }

    assert_eq!(response.headers()[header::ALLOW], "GET,HEAD");
    assert_eq!(response.headers()[header::CONTENT_LENGTH], "32");
}

#[tokio::test]
async fn each_kind_of_response_has_its_own_limit() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let languages = Languages::new(["en", "ko"]).unwrap();
    let success = || Response::new(Bytes::from_static(ORIGINAL_BODY.as_bytes()));
    let plain = || {
        let mut response = success();
        *response.status_mut() = StatusCode::BAD_REQUEST;

        response
    };

    let kept = || {
        let mut response = plain();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));

        response
    };

    let marked = || {
        Error::from_kind(Kind::NotFound)
            .into_response()
            .map(|_| Bytes::from_static(ORIGINAL_BODY.as_bytes()))
    };

    for (mut original, path, header_names, fits) in [
        (plain(), "/", 6_545, true),
        (plain(), "/", 6_546, false),
        (plain(), "/", HEADER_MAP_CAPACITY, false),
        (kept(), "/", 6_549, true),
        (kept(), "/", 6_550, false),
        (success(), "/", 6_549, true),
        (success(), "/", 6_550, false),
        (marked(), "/", 6_547, true),
        (marked(), "/", 6_548, false),
        (marked(), "/", HEADER_MAP_CAPACITY, false),
        (plain(), "/read", 6_545, true),
        (plain(), "/read", 6_546, false),
        (kept(), "/read", 6_547, true),
        (kept(), "/read", 6_548, false),
        (success(), "/read", 6_547, true),
        (success(), "/read", 6_548, false),
        (marked(), "/read", 6_547, true),
    ] {
        let status = original.status();
        let headers = original.headers_mut();
        for index in 0..header_names - headers.keys_len() {
            headers.insert(filled_name(index), HeaderValue::from_static("filled"));
        }

        assert_eq!(headers.keys_len(), header_names);

        let reply = move || async move { original.map(Body::from) };
        let routes = Router::new()
            .route("/", get(reply.clone()))
            .route("/read", get(move |_: Language| reply()));
        let router = Http::new(routes)
            .languages(languages)
            .without_compression()
            .into_router(lifecycle.handle());
        let request = Request::get(path)
            .header("x-request-id", "known-id")
            .body(Body::empty())
            .unwrap();

        let response = call(&router, request).await;
        assert_known_request_id(&response);
        if fits {
            assert_eq!(response.status(), status, "{path} {status}: {header_names}");
        } else {
            assert_eq!(response.status(), 500, "{path} {status}: {header_names}");
            assert_saturation_problem(&response);
            let vary: Vec<_> = response.headers().get_all(header::VARY).iter().collect();
            assert_eq!(vary, ["Accept-Language"]);
        }
    }
}

// The header for an unread body is added to the finished response, where hyper would add its
// own, so it takes no room among the names that the routes return.
#[tokio::test]
async fn an_unread_body_takes_no_room_among_the_response_header_names() {
    let mut prepared = original_response();
    *prepared.headers_mut() = limit_headers(HEADER_MAP_CAPACITY, RESPONSE_NAME_LIMIT);
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let (router, _) = prepared_router(lifecycle.handle(), prepared);
    // Longer than what the service reads and drops.
    let request = Request::post("/")
        .header("x-request-id", "known-id")
        .body(Body::from(vec![0; 2 * 1024 * 1024 + 1]))
        .unwrap();

    let response = call(&router, request).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONNECTION], "close");
    assert_known_request_id(&response);
}

#[tokio::test]
async fn connection_close_returns_the_replacement_problem() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let mut prepared = original_response();
    *prepared.headers_mut() = limit_headers(HEADER_MAP_CAPACITY, NEARLY_FULL_NAMES);
    let (router, calls) = prepared_router(lifecycle.handle(), prepared);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = stopped.await;
        })
        .into_future();
    let client = async move {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let request = format!(
            "POST / HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\
             Content-Length: 0\r\nx-request-id: known-id\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        stop.send(()).unwrap();

        response
    };

    let (served, response) = timeout(Duration::from_secs(5), async {
        tokio::join!(server, client)
    })
    .await
    .unwrap();
    served.unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let mut lines = head.lines();
    assert_eq!(lines.next(), Some("HTTP/1.1 500 Internal Server Error"));
    let ids: Vec<_> = lines
        .clone()
        .filter_map(|line| line.strip_prefix("x-request-id: "))
        .collect();
    assert_eq!(ids, ["known-id"]);
    assert!(lines.all(|line| !line.starts_with(FILLED_HEADER_PREFIX)));
    assert!(body.contains(builtin::INTERNAL.as_str()));
    assert!(!body.contains(ORIGINAL_BODY));
}

fn original_response() -> Response<Bytes> {
    let body = Bytes::from(format!("{ORIGINAL_BODY:32}"));
    assert_eq!(body.len(), 32);

    Response::builder()
        .status(StatusCode::OK)
        .body(body)
        .unwrap()
}

async fn call_prepared(prepared: Response<Bytes>) -> Response<Bytes> {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let (router, calls) = prepared_router(lifecycle.handle(), prepared);
    let request = Request::post("/")
        .header("x-request-id", "known-id")
        .body(Body::empty())
        .unwrap();

    let response = call(&router, request).await;
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    response
}

// Answers the POST fallback on `/` with `prepared` and counts the handler calls.
fn prepared_router(lifecycle: Handle, prepared: Response<Bytes>) -> (Router, Arc<AtomicUsize>) {
    let prepared = Arc::new(prepared);
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = Arc::clone(&calls);
    let handler = move || async move {
        handler_calls.fetch_add(1, Ordering::Relaxed);

        prepared.as_ref().clone().map(Body::from)
    };

    let route = get(|| async { StatusCode::OK }).fallback(handler);
    let routes = Router::new().route("/", route);

    (Http::new(routes).into_router(lifecycle), calls)
}
