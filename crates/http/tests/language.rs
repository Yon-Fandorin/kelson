//! The language of each request: what handlers take, what errors are translated into and which
//! headers name it.

#![cfg(test)]

use std::{future, time::Duration};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{DefaultBodyLimit, Request},
    http::{self, HeaderMap, HeaderValue, StatusCode, header, request::Builder},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use kelson_error::{Error, Kind, Renderer, ResponseField, builtin};
use kelson_http::{
    Http, RequestTimeout,
    i18n::{Language, Languages, RequestLanguage},
    lifecycle::Lifecycle,
};
use serde_json::Value;
use tower::ServiceExt;

mod text {
    kelson_http::i18n::texts!("tests/locales", ["en", "ko"]);
}

// More languages than `text`, and another translation of `store-busy`.
mod extra {
    kelson_http::i18n::texts!("tests/extra_locales", ["en", "ko", "ja"]);
}

// The header by which the middleware of these tests learns the user's choice.
const CHOICE: &str = "x-language";

#[tokio::test]
async fn a_handler_takes_the_language_of_the_request() {
    let service = serve(Http::new(routes()).texts(text::all()));

    let response = fetch(&service, "/language", "en;q=0.1, ko-KR").await;
    assert_eq!(response.body(), "ko");
    assert_eq!(values(&response, header::VARY), ["Accept-Language"]);
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "ko");

    let response = fetch(&service, "/language", "fr").await;
    assert_eq!(response.body(), "en");
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "en");
}

#[tokio::test]
async fn a_response_that_did_not_read_the_language_names_none() {
    let service = serve(Http::new(routes()).texts(text::all()));

    for path in ["/plain", "/handle"] {
        let response = fetch(&service, path, "ko").await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(!response.headers().contains_key(header::VARY), "{path}");
        let language = response.headers().get(header::CONTENT_LANGUAGE);
        assert_eq!(language, None, "{path}");
    }
}

#[tokio::test]
async fn a_not_modified_response_varies_but_adds_no_content_language() {
    let service = serve(Http::new(routes()).texts(text::all()));

    // The handler's own `Content-Language` stays, and kelson adds none.
    for (path, expected) in [("/cached", None), ("/own-cached", Some("fr"))] {
        let request = request(path, "ko")
            .header(header::IF_NONE_MATCH, "\"1\"")
            .body(Body::empty())
            .unwrap();

        let response = call(&service, request).await;

        assert_eq!(response.status(), StatusCode::NOT_MODIFIED, "{path}");
        assert_eq!(
            values(&response, header::VARY),
            ["Accept-Language"],
            "{path}"
        );
        let named = response.headers().get(header::CONTENT_LANGUAGE);
        assert_eq!(
            named.map(|value| value.to_str().unwrap()),
            expected,
            "{path}"
        );
    }
}

#[tokio::test]
async fn the_headers_of_the_application_stay() {
    let service = serve(Http::new(routes()).texts(text::all()));

    let response = fetch(&service, "/own", "ko").await;

    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "fr");
    assert_eq!(
        values(&response, header::VARY),
        ["Origin", "*", "Accept-Language"]
    );
}

#[tokio::test]
async fn a_middleware_chooses_the_language_of_handlers_and_errors() {
    let service = serve(Http::new(routes()).texts(text::all()));
    let chosen = |path: &str, tag: &str| {
        request(path, "en")
            .header(CHOICE, tag)
            .body(Body::empty())
            .unwrap()
    };

    let response = call(&service, chosen("/language", "ko-KR")).await;
    assert_eq!(response.body(), "ko");
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "ko");

    let response = call(&service, chosen("/busy", "ko")).await;
    assert_eq!(detail(&response), "잠시 후 다시 시도하세요.");
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "ko");

    // An unsupported choice changes nothing.
    let request = request("/language", "ko").header(CHOICE, "fr");
    let response = call(&service, request.body(Body::empty()).unwrap()).await;
    assert_eq!(response.body(), "ko");
}

#[tokio::test]
async fn content_language_names_what_the_handler_read() {
    let service = serve(Http::new(routes()).texts(text::all()));

    let response = fetch(&service, "/late", "en").await;

    assert_eq!(response.body(), "en");
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "en");
}

#[tokio::test(start_paused = true)]
async fn every_error_response_is_in_the_language_of_the_request() {
    let service = serve(Http::new(routes()).texts(text::all()));
    let cases = [
        ("GET", "/busy", 429, "store.busy"),
        ("GET", "/panic", 500, builtin::INTERNAL.as_str()),
        // Past the timeout when it reaches the layer, and while the handler runs.
        ("GET", "/late-already", 504, builtin::TIMEOUT.as_str()),
        ("GET", "/forever", 504, builtin::TIMEOUT.as_str()),
        ("POST", "/upload", 413, builtin::PAYLOAD_TOO_LARGE.as_str()),
        ("POST", "/json", 415, builtin::INVALID_REQUEST.as_str()),
        ("GET", "/missing", 404, "kelson.not_found"),
    ];

    // The header alone, and a middleware that chose against it.
    for (accept, choice) in [("ko", None), ("en", Some("ko"))] {
        for (method, path, status, code) in cases {
            let mut request = request(path, accept).method(method);
            if let Some(choice) = choice {
                request = request.header(CHOICE, choice);
            }

            let request = request.body(Body::from("more than four bytes")).unwrap();

            let response = call(&service, request).await;

            let case = format!("{path} {choice:?}");
            assert_eq!(response.status(), status, "{case}");
            assert_eq!(body(&response)["code"], code, "{case}");
            assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "ko", "{case}");
            let vary = values(&response, header::VARY);
            assert!(vary.contains(&"Accept-Language"), "{case}: {vary:?}");
        }
    }
}

#[tokio::test]
async fn languages_alone_give_handlers_the_language() {
    let languages = Languages::new(["en", "ko"]).unwrap();
    let service = serve(Http::new(routes()).languages(languages));

    let response = fetch(&service, "/language", "ko").await;
    assert_eq!(response.body(), "ko");

    // Without `texts` only kelson's own errors have Korean.
    let response = fetch(&service, "/missing", "ko").await;
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "ko");
}

#[tokio::test]
async fn a_listed_language_wins_over_the_texts_in_either_order() {
    let languages = Languages::new(["en"]).unwrap();
    let before = Http::new(routes()).languages(languages).texts(text::all());
    let after = Http::new(routes()).texts(text::all()).languages(languages);

    for http in [before, after] {
        let response = fetch(&serve(http), "/language", "ko").await;
        assert_eq!(response.body(), "en");
    }
}

#[tokio::test]
async fn listed_languages_keep_the_error_translations_of_the_texts() {
    let languages = Languages::new(["en", "ko"]).unwrap();
    let service = serve(Http::new(routes()).languages(languages).texts(text::all()));

    let response = fetch(&service, "/busy", "ko").await;

    assert_eq!(detail(&response), "잠시 후 다시 시도하세요.");
}

#[tokio::test]
async fn later_texts_add_error_translations_and_keep_the_languages() {
    let service = serve(Http::new(routes()).texts(text::all()).texts(extra::all()));

    // `ja` is only in the later list.
    let response = fetch(&service, "/language", "ja").await;
    assert_eq!(response.body(), "en");

    // Both translate `store-busy`, and the first one is asked first.
    let response = fetch(&service, "/busy", "ko").await;
    assert_eq!(detail(&response), "잠시 후 다시 시도하세요.");
    let response = fetch(&service, "/shop", "ko").await;
    assert_eq!(detail(&response), "가게가 문을 닫았습니다.");
}

#[tokio::test]
async fn the_renderer_adds_fields_and_its_catalog_comes_first() {
    let renderer = || {
        Renderer::new()
            .include([ResponseField::Status])
            .with_catalog(extra::all())
    };

    let before = Http::new(routes()).renderer(renderer()).texts(text::all());
    let after = Http::new(routes()).texts(text::all()).renderer(renderer());

    for http in [before, after] {
        let response = fetch(&serve(http), "/busy", "ko").await;
        assert_eq!(detail(&response), "가게가 붐빕니다.");
        assert_eq!(body(&response)["status"], 429);
    }
}

#[tokio::test]
async fn two_routers_in_one_process_translate_with_their_own() {
    let first = serve(Http::new(routes()).texts(text::all()));
    let second = serve(Http::new(routes()).texts(extra::all()));
    // Without languages, the middleware of `routes` would refuse every request.
    let third = serve(Http::new(Router::new().route("/busy", get(busy))));

    for (service, expected, language) in [
        (&first, "잠시 후 다시 시도하세요.", Some("ko")),
        (&second, "가게가 붐빕니다.", Some("ko")),
        // The application's own message, which names no language.
        (&third, "Busy.", None),
        (&first, "잠시 후 다시 시도하세요.", Some("ko")),
    ] {
        let response = fetch(service, "/busy", "ko").await;
        assert_eq!(detail(&response), expected);
        let named = response.headers().get(header::CONTENT_LANGUAGE);
        assert_eq!(named.map(|value| value.to_str().unwrap()), language);
    }
}

#[tokio::test]
async fn an_untranslated_error_names_no_language_to_a_handler_that_read_one() {
    let service = serve(Http::new(routes()).texts(text::all()));

    let response = fetch(&service, "/untranslated", "ko").await;

    assert_eq!(detail(&response), "Own words.");
    assert_eq!(response.headers().get(header::CONTENT_LANGUAGE), None);
    let vary = values(&response, header::VARY);
    assert!(vary.contains(&"Accept-Language"), "{vary:?}");
}

fn routes() -> Router {
    let limited = post(|_: Bytes| async {}).layer(DefaultBodyLimit::max(4));
    let timed_out = get(|| async { "unreachable" }).layer(RequestTimeout::new(Duration::ZERO));

    Router::new()
        .route("/language", get(language))
        .route("/plain", get(|| async { "plain" }))
        // Taking the handle reads nothing.
        .route("/handle", get(|_: RequestLanguage| async { "handle" }))
        .route("/cached", get(cached))
        .route("/own-cached", get(own_cached))
        .route("/own", get(own_headers))
        .route("/late", get(late_choice))
        .route("/busy", get(busy))
        .route(
            "/shop",
            get(|| async { Error::new(Kind::NotFound, "shop.closed") }),
        )
        .route("/untranslated", get(untranslated))
        .route("/panic", get(panic))
        .route("/late-already", timed_out)
        .route("/forever", get(future::pending::<()>))
        .route("/upload", limited)
        .route("/json", post(|_: axum::Json<u32>| async {}))
        .layer(middleware::from_fn(choose))
}

async fn choose(requested: RequestLanguage, request: Request, next: Next) -> Response {
    if let Some(tag) = request
        .headers()
        .get(CHOICE)
        .and_then(|value| value.to_str().ok())
    {
        requested.set(tag);
    }

    next.run(request).await
}

async fn language(language: Language) -> String {
    language.to_string()
}

async fn cached(language: Language, headers: HeaderMap) -> Response {
    if headers.contains_key(header::IF_NONE_MATCH) {
        return StatusCode::NOT_MODIFIED.into_response();
    }

    language.to_string().into_response()
}

async fn own_cached(_: Language) -> impl IntoResponse {
    (StatusCode::NOT_MODIFIED, [(header::CONTENT_LANGUAGE, "fr")])
}

async fn own_headers(_: Language) -> Response {
    let mut response = "own".into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_LANGUAGE, HeaderValue::from_static("fr"));
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));
    headers.append(header::VARY, HeaderValue::from_static("*"));

    response
}

async fn late_choice(requested: RequestLanguage) -> String {
    let read = requested.get();
    requested.set("ko");

    read.to_string()
}

async fn busy() -> Error {
    Error::new(Kind::ResourceExhausted, "store.busy")
        .with_status(429)
        .with_public_message("Busy.")
}

async fn untranslated(_: Language) -> Error {
    Error::new(Kind::ResourceExhausted, "store.full").with_public_message("Own words.")
}

async fn panic() {
    panic!("a handler panics");
}

// A router that admits requests for as long as it lives.
struct Service {
    router: Router,
    _lifecycle: Lifecycle,
}

fn serve(http: Http) -> Service {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    Service {
        router: http.into_router(lifecycle.handle()),
        _lifecycle: lifecycle,
    }
}

fn request(path: &str, accept_language: &str) -> Builder {
    http::Request::builder()
        .uri(path)
        .header(header::ACCEPT_LANGUAGE, accept_language)
}

async fn fetch(service: &Service, path: &str, accept_language: &str) -> http::Response<Bytes> {
    let request = request(path, accept_language).body(Body::empty()).unwrap();

    call(service, request).await
}

async fn call(service: &Service, request: Request) -> http::Response<Bytes> {
    let response = service.router.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();

    http::Response::from_parts(parts, to_bytes(body, 4096).await.unwrap())
}

fn values(response: &http::Response<Bytes>, name: header::HeaderName) -> Vec<&str> {
    response
        .headers()
        .get_all(name)
        .iter()
        .map(|value| value.to_str().unwrap())
        .collect()
}

fn body(response: &http::Response<Bytes>) -> Value {
    serde_json::from_slice(response.body()).unwrap()
}

fn detail(response: &http::Response<Bytes>) -> String {
    body(response)["detail"].as_str().unwrap().to_owned()
}
