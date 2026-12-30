use axum::{
    Router,
    body::{Body, Bytes},
    http::{Request, StatusCode, header},
    response::{Html, Response},
    routing::{get, post},
};
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{
    Http,
    i18n::{Language, Languages},
    lifecycle::Lifecycle,
};

use super::support::{call, fetch};

#[tokio::test]
async fn gzip_skips_validators_and_keeps_the_default_size_limit() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let mut routes = Router::new()
        .route("/large", get(|| async { "hello".repeat(200) }))
        .route("/small", get(|| async { "hello" }));
    let validators = [
        "etag",
        "content-digest",
        "repr-digest",
        "digest",
        "content-md5",
    ];
    for name in validators {
        routes = routes.route(
            &format!("/{name}"),
            get(move || async move { ([(name, r#""original""#)], "hello".repeat(200)) }),
        );
    }

    let router = Http::new(routes).into_router(lifecycle.handle());
    let large = fetch_gzip(&router, "/large").await;
    assert_encoding(&large);

    let small = fetch_gzip(&router, "/small").await;
    assert!(!small.headers().contains_key(header::CONTENT_ENCODING));
    assert_eq!(small.body(), "hello");

    for name in validators {
        let response = fetch_gzip(&router, &format!("/{name}")).await;
        assert_eq!(response.status(), 200, "{name}");
        assert!(
            !response.headers().contains_key(header::CONTENT_ENCODING),
            "{name}"
        );
        assert_eq!(response.headers()[name], r#""original""#);
        assert_eq!(response.body(), "hello".repeat(200).as_bytes(), "{name}");
    }
}

#[tokio::test]
async fn without_compression_preserves_the_status_when_no_encoding_is_acceptable() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        post(|| async { (StatusCode::CREATED, "hello".repeat(200)) }),
    );
    let router = Http::new(routes.clone()).into_router(lifecycle.handle());
    let plain = Http::new(routes)
        .without_compression()
        .into_router(lifecycle.handle());
    let request = |offer: &str| {
        Request::post("/")
            .header(header::ACCEPT_ENCODING, offer)
            .body(Body::empty())
            .unwrap()
    };

    let expected = if cfg!(feature = "compression") {
        StatusCode::NOT_ACCEPTABLE
    } else {
        StatusCode::CREATED
    };

    for offer in ["*;q=0", "identity;q=0", "br, identity;q=0"] {
        let response = call(&router, request(offer)).await;
        let uncompressed = call(&plain, request(offer)).await;
        assert_eq!(response.status(), expected, "{offer}");
        assert_eq!(uncompressed.status(), StatusCode::CREATED, "{offer}");
        assert_eq!(response.body(), uncompressed.body(), "{offer}");
    }
}

#[tokio::test]
async fn without_compression_keeps_the_length_and_varies_only_as_requested() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        get(|_: Language| async {
            let headers = [(header::VARY, "Origin"), (header::CONTENT_LENGTH, "1000")];

            (headers, "hello".repeat(200))
        }),
    );
    let router = Http::new(routes)
        .languages(Languages::new(["en", "ko"]).unwrap())
        .without_compression()
        .into_router(lifecycle.handle());

    let response = fetch_gzip(&router, "/").await;
    let headers = response.headers();
    assert!(!headers.contains_key(header::CONTENT_ENCODING));
    assert_eq!(headers[header::CONTENT_LENGTH], "1000");
    let vary: Vec<_> = headers.get_all(header::VARY).iter().collect();
    assert_eq!(vary, ["Origin", "Accept-Language"]);
    assert_eq!(response.body(), "hello".repeat(200).as_bytes());
}

#[tokio::test]
async fn validators_survive_only_when_the_original_body_is_kept() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let headers = [
        ("etag", r#""v1""#),
        ("content-digest", "original"),
        ("repr-digest", "original"),
        ("digest", "original"),
        ("content-md5", "original"),
        ("set-cookie", "session=1"),
    ];
    let routes = Router::new()
        .route("/ok", get(move || async move { (headers, "original") }))
        .route(
            "/bad",
            get(move || async move { (StatusCode::BAD_REQUEST, headers, "original") }),
        );
    let router = Http::new(routes).into_router(lifecycle.handle());

    let ok = fetch(&router, "/ok").await;
    let bad = fetch(&router, "/bad").await;
    assert_eq!(ok.body(), "original");
    assert_eq!(ok.headers()[header::ETAG], r#""v1""#);
    assert!(!bad.headers().contains_key(header::ETAG));
    assert_problem(&bad, builtin::INVALID_REQUEST);
    assert_eq!(bad.headers()[header::SET_COOKIE], "session=1");

    let negotiated = fetch_gzip(&router, "/bad").await;
    assert_eq!(negotiated.status(), 400);
    assert_encoding(&negotiated);
    assert_eq!(negotiated.headers()[header::SET_COOKIE], "session=1");

    for name in ["content-digest", "repr-digest", "digest", "content-md5"] {
        assert_eq!(ok.headers()[name], "original");
        assert!(!bad.headers().contains_key(name), "{name}");
        assert!(!negotiated.headers().contains_key(name), "{name}");
    }
}

#[tokio::test]
async fn gzip_treats_a_kept_error_body_like_any_other() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route(
            "/large",
            get(|| async { (StatusCode::UNPROCESSABLE_ENTITY, Html("hello".repeat(200))) }),
        )
        .route(
            "/etag",
            get(|| async {
                let etag = [(header::ETAG, r#""v1""#)];

                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    etag,
                    Html("hello".repeat(200)),
                )
            }),
        );
    let router = Http::new(routes).into_router(lifecycle.handle());

    let large = fetch_gzip(&router, "/large").await;
    assert_eq!(large.status(), 422);
    assert_encoding(&large);

    let validated = fetch_gzip(&router, "/etag").await;
    assert_eq!(validated.headers()[header::ETAG], r#""v1""#);
    assert!(!validated.headers().contains_key(header::CONTENT_ENCODING));
    assert_eq!(validated.body(), "hello".repeat(200).as_bytes());
}

fn assert_encoding(response: &Response<Bytes>) {
    if cfg!(feature = "compression") {
        assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
        assert!(response.body().starts_with(&[31, 139]));
    } else {
        assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
        assert!(!response.body().starts_with(&[31, 139]));
    }
}

async fn fetch_gzip(router: &Router, path: &str) -> Response<Bytes> {
    let request = Request::get(path)
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(Body::empty())
        .unwrap();

    call(router, request).await
}
