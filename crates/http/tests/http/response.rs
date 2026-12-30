use std::{
    panic,
    sync::{Arc, mpsc},
};

use axum::{
    Extension, Form, Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query},
    http::{HeaderMap, HeaderName, HeaderValue, Request, StatusCode, header},
    response::{Html, Response},
    routing::{get, post},
};
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{
    Http,
    lifecycle::{Handle, Lifecycle},
};
use serde::Deserialize;
use tower_http::limit::RequestBodyLimitLayer;

use super::{
    chain,
    headers::ORIGINAL_BODY,
    support::{call, fetch},
};

const APP_BODY: &str = "private detail";

#[tokio::test]
async fn a_handler_panic_payload_cannot_replace_the_problem() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let (seen, observed) = mpsc::channel();
    let routes = Router::new().route(
        "/",
        get(move || async move {
            let payload = Arc::new(chain::Chain(2));
            seen.send(Arc::downgrade(&payload)).unwrap();
            panic::panic_any(payload);
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());

    let response = fetch(&router, "/").await;
    assert_eq!(response.status(), 500);
    assert_problem(&response, builtin::INTERNAL);
    assert!(observed.try_recv().unwrap().upgrade().is_none());
    assert_eq!(response.headers()["x-request-id"].len(), 32);
}

#[tokio::test]
async fn plain_bodies_of_other_statuses_are_kept() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/{status}",
        get(|Path(status): Path<u16>| async move {
            (StatusCode::from_u16(status).unwrap(), "private detail")
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());

    for status in [401, 403, 409, 429, 503] {
        let response = fetch(&router, &format!("/{status}")).await;
        assert_eq!(response.status(), status);
        assert_eq!(response.body(), "private detail", "{status}");
    }
}

#[tokio::test]
async fn application_bodies_of_another_media_type_are_kept() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    for content_type in [
        "application/json",
        "application/problem+json",
        "Application/JSON; Charset=UTF-8",
        "text/html; charset=utf-8",
        "text/html ;charset=utf-8",
        "text/html;;charset=utf-8",
        r#"text/html; note="a\"b""#,
    ] {
        for status in [400, 404, 405, 413, 415, 422] {
            let router = answering(lifecycle.handle(), status, &[content_type.as_bytes()]);
            let response = fetch(&router, "/").await;
            let case = format!("{status} {content_type}");
            assert_eq!(response.status(), status, "{case}");
            assert_eq!(response.body(), APP_BODY, "{case}");
            let headers = response.headers();
            assert_eq!(headers[header::CONTENT_TYPE], content_type, "{case}");
            assert_eq!(headers[header::ETAG], r#""app""#, "{case}");
            assert!(!headers.contains_key(header::CACHE_CONTROL), "{case}");
            assert!(!headers.contains_key(header::VARY), "{case}");
        }
    }
}

#[tokio::test]
async fn bodies_without_another_media_type_are_replaced() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    for content_types in [
        &[][..],
        &[b"text/plain".as_slice()],
        &[b"text/plain; charset=utf-8"],
        &[b"Text/Plain;Charset=UTF-8"],
        &[b"text/plain ; charset=utf-8"],
        &[b""],
        &[b"json"],
        &[b"text/"],
        &[b"application/json, text/plain"],
        &[b"application/json\xff"],
        &[b"application/json", b"application/json"],
        &[b"text/plain; charset=utf-8", b"application/json"],
        &[b"application/json", b"text/plain"],
    ] {
        for (status, code) in [
            (400, builtin::INVALID_REQUEST),
            (404, "kelson.not_found".into()),
            (405, builtin::INVALID_REQUEST),
            (413, builtin::PAYLOAD_TOO_LARGE),
            (415, builtin::INVALID_REQUEST),
            (422, builtin::INVALID_REQUEST),
        ] {
            let router = answering(lifecycle.handle(), status, content_types);
            let response = fetch(&router, "/").await;
            let case = format!("{status} {content_types:?}");
            assert_eq!(response.status(), status, "{case}");
            assert_problem(&response, code);
            assert!(!String::from_utf8_lossy(response.body()).contains(APP_BODY));
            assert!(!response.headers().contains_key(header::ETAG), "{case}");
        }
    }
}

#[tokio::test]
async fn a_500_body_is_replaced_whatever_its_type() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    // A 500 body can hold internal diagnostics whatever its type says.
    for content_type in ["text/plain", "application/json"] {
        let router = answering(lifecycle.handle(), 500, &[content_type.as_bytes()]);
        let response = fetch(&router, "/").await;
        assert_eq!(response.status(), 500, "{content_type}");
        assert_problem(&response, builtin::INTERNAL);
        assert!(!String::from_utf8_lossy(response.body()).contains(APP_BODY));
    }
}

#[tokio::test]
async fn a_replaced_body_takes_only_its_own_headers_with_it() {
    #[derive(Clone)]
    struct Kept;

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        get(|| async {
            Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .header(header::CONTENT_TYPE, "text/plain")
                .header(header::SET_COOKIE, "session=1")
                .header(header::SET_COOKIE, "theme=dark")
                .header(header::VARY, "Origin")
                .header(header::CACHE_CONTROL, "public")
                .header(header::CACHE_CONTROL, "max-age=60")
                .header(header::CONTENT_LENGTH, "13")
                .header(header::CONTENT_ENCODING, "br")
                .header(header::CONTENT_RANGE, "bytes 0-12/13")
                .header(header::TRANSFER_ENCODING, "chunked")
                .header(header::TRAILER, "expires")
                .header(header::LAST_MODIFIED, "Tue, 22 Dec 2026 00:00:00 GMT")
                .header(header::CONTENT_LOCATION, "/original")
                .extension(Kept)
                .body(Body::from(ORIGINAL_BODY))
                .unwrap()
        }),
    );
    let router = Http::new(routes)
        .without_compression()
        .into_router(lifecycle.handle());

    let response = fetch(&router, "/").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_problem(&response, builtin::INVALID_REQUEST);
    assert!(response.extensions().get::<Kept>().is_some());
    let headers = response.headers();
    // Axum sets the length of the replacement after the old headers are removed.
    assert_eq!(
        headers[header::CONTENT_LENGTH],
        response.body().len().to_string()
    );
    for name in [
        header::CONTENT_ENCODING,
        header::CONTENT_RANGE,
        header::TRANSFER_ENCODING,
        header::TRAILER,
        header::LAST_MODIFIED,
        header::CONTENT_LOCATION,
    ] {
        assert!(!headers.contains_key(&name), "{name}");
    }

    assert_eq!(
        values(headers, header::CONTENT_TYPE),
        ["application/problem+json"]
    );
    assert_eq!(
        values(headers, header::SET_COOKIE),
        ["session=1", "theme=dark"]
    );
    assert_eq!(values(headers, header::VARY), ["Origin", "Accept-Language"]);
    assert_eq!(values(headers, header::CACHE_CONTROL), ["no-store"]);
}

#[tokio::test]
async fn a_fallback_of_the_application_keeps_its_page() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route("/", get(|| async { "ok" }))
        .fallback(|| async { (StatusCode::NOT_FOUND, Html("<h1>Gone</h1>")) });
    let router = Http::new(routes).into_router(lifecycle.handle());

    let response = fetch(&router, "/missing").await;
    assert_eq!(response.status(), 404);
    assert_eq!(response.body(), "<h1>Gone</h1>");
}

#[tokio::test]
async fn axum_rejections_and_route_misses_become_problems_without_the_input() {
    #[derive(Clone, Deserialize)]
    struct Count {
        #[allow(dead_code)]
        count: u32,
    }

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route("/query", get(|_: Query<Count>| async { "ok" }))
        .route("/path/{count}", get(|_: Path<Count>| async { "ok" }))
        .route("/json", post(|_: Json<Count>| async { "ok" }))
        .route("/form", post(|_: Form<Count>| async { "ok" }))
        .route("/extension", get(|_: Extension<Count>| async { "ok" }))
        .route(
            "/limit",
            post(|_: Bytes| async { "ok" }).layer(DefaultBodyLimit::max(4)),
        )
        .route(
            "/tower-limit",
            post(|_: Bytes| async { "ok" }).layer(RequestBodyLimitLayer::new(4)),
        )
        .nest("/nested", Router::new().route("/", get(|| async { "ok" })));
    let router = Http::new(routes).into_router(lifecycle.handle());
    let json = |body: &'static str| {
        Request::post("/json")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    };

    let form = |content_type: &str| {
        Request::post("/form")
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from("count=private"))
            .unwrap()
    };

    let getting = |path: &str| Request::get(path).body(Body::empty()).unwrap();
    let posting =
        |path: &str, body: &'static str| Request::post(path).body(Body::from(body)).unwrap();

    for (request, status, code) in [
        (
            getting("/query?count=private"),
            400,
            builtin::INVALID_REQUEST,
        ),
        (getting("/path/private"), 400, builtin::INVALID_REQUEST),
        (posting("/json", "private"), 415, builtin::INVALID_REQUEST),
        (json("{private"), 400, builtin::INVALID_REQUEST),
        (
            json(r#"{"count":"private"}"#),
            422,
            builtin::INVALID_REQUEST,
        ),
        (form("text/plain"), 415, builtin::INVALID_REQUEST),
        (
            form("application/x-www-form-urlencoded"),
            422,
            builtin::INVALID_REQUEST,
        ),
        (getting("/extension"), 500, builtin::INTERNAL),
        (
            posting("/limit", "private"),
            413,
            builtin::PAYLOAD_TOO_LARGE,
        ),
        (
            posting("/tower-limit", "private"),
            413,
            builtin::PAYLOAD_TOO_LARGE,
        ),
        (getting("/private"), 404, "kelson.not_found".into()),
        (getting("/nested/private"), 404, "kelson.not_found".into()),
        (posting("/path/1", "private"), 405, builtin::INVALID_REQUEST),
    ] {
        let case = format!("{} {}", request.method(), request.uri());
        let response = call(&router, request).await;
        assert_eq!(response.status(), status, "{case}");
        assert_problem(&response, code);
        if status == 405 {
            assert_eq!(response.headers()[header::ALLOW], "GET,HEAD");
        }

        let body = String::from_utf8_lossy(response.body());
        assert!(!body.contains("private"), "{case}: {body}");
    }
}

#[tokio::test]
async fn head_gets_the_headers_of_get() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    for content_types in [&[b"application/json".as_slice()][..], &[b"text/plain"]] {
        let router = answering(lifecycle.handle(), 404, content_types);
        let request = |method: &str| {
            Request::builder()
                .method(method)
                .uri("/")
                .header("x-request-id", "same")
                .body(Body::empty())
                .unwrap()
        };

        let get = call(&router, request("GET")).await;
        let head = call(&router, request("HEAD")).await;
        assert_eq!(head.status(), 404, "{content_types:?}");
        assert_eq!(head.headers(), get.headers(), "{content_types:?}");
        assert!(head.body().is_empty(), "{content_types:?}");
        assert!(!get.body().is_empty(), "{content_types:?}");
    }
}

// Serves `status` with each of `content_types` on its own line, an application body and its
// validator.
fn answering(lifecycle: Handle, status: u16, content_types: &[&[u8]]) -> Router {
    let content_types: Vec<_> = content_types
        .iter()
        .map(|value| HeaderValue::from_bytes(value).unwrap())
        .collect();
    let routes = Router::new().route(
        "/",
        get(move || async move {
            let mut response = Response::new(Body::from(APP_BODY));
            *response.status_mut() = StatusCode::from_u16(status).unwrap();
            let headers = response.headers_mut();
            for value in content_types {
                headers.append(header::CONTENT_TYPE, value);
            }

            headers.insert(header::ETAG, HeaderValue::from_static(r#""app""#));

            response
        }),
    );

    Http::new(routes).into_router(lifecycle)
}

fn values(headers: &HeaderMap, name: HeaderName) -> Vec<&HeaderValue> {
    headers.get_all(name).iter().collect()
}
