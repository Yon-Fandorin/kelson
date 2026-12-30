//! Axum handlers and extractors use the same HTTP error renderer.

#![cfg(feature = "axum")]

use std::{collections::BTreeMap, time::Duration};

use axum::{
    BoxError, Router,
    body::{Body, to_bytes},
    extract::DefaultBodyLimit,
    http::Request,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use kelson_error::{
    Error, ErrorExtension, HttpRendererAlreadySet, Json, Kind, Path, Query, RenderContext,
    Renderer, builtin, init_http_renderer,
};
use kelson_i18n::Languages;
use serde::{Deserialize, Serialize, Serializer, ser::Error as _};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn json_body(response: Response) -> Result<Value, BoxError> {
    let bytes = to_bytes(response.into_body(), 4096).await?;

    Ok(serde_json::from_slice(&bytes)?)
}

#[test]
fn the_first_error_response_installs_the_default_renderer() {
    drop(Error::from_kind(Kind::NotFound).into_response());
    assert_eq!(
        init_http_renderer(Renderer::new()),
        Err(HttpRendererAlreadySet)
    );
}

#[tokio::test]
async fn responds_with_problem_details() {
    let error = Error::new(Kind::Unavailable, "kelson.draining")
        .with_public_message("shutting down")
        .with_retry_after(Duration::from_millis(200));
    let response = error.into_response();

    assert_eq!(response.status(), 503);
    let headers = response.headers();
    assert_eq!(headers["content-type"], "application/problem+json");
    assert_eq!(headers["retry-after"], "1");
    assert!(response.extensions().get::<ErrorExtension>().is_some());

    let value = json_body(response).await.unwrap();
    assert_eq!(value["code"], "kelson.draining");
    assert!(value.get("status").is_none());

    // The common message of a kind is English, and the header says so.
    let response = Error::from_kind(Kind::NotFound).into_response();
    assert_eq!(response.headers()["content-language"], "en");
}

#[tokio::test]
async fn json_serialization_failure_hides_the_serializers_message() {
    struct Broken;

    impl Serialize for Broken {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(S::Error::custom("private value"))
        }
    }

    let response = Json(Broken).into_response();
    assert_eq!(response.status(), 500);
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );
    let error = &response.extensions().get::<ErrorExtension>().unwrap().0;
    assert_eq!(error.code(), builtin::INTERNAL);
    assert!(!format!("{:?}", error.to_record()).contains("private value"));

    assert_eq!(
        json_body(response).await.unwrap(),
        json!({"code": builtin::INTERNAL, "detail": Kind::Internal.default_message()})
    );
}

#[derive(Deserialize)]
struct Params {
    page: u32,
}

#[derive(Deserialize)]
struct Input {
    qty: u32,
}

#[tokio::test]
async fn invalid_requests_return_safe_problem_details() {
    async fn handler(
        Path(id): Path<u64>,
        Query(params): Query<Params>,
        Json(input): Json<Input>,
    ) -> Json<(u64, u32, u32)> {
        Json((id, params.page, input.qty))
    }

    let app = Router::new()
        .route("/orders/{id}", post(handler))
        .layer(DefaultBodyLimit::max(24));
    let languages = Languages::new(["en", "ko"]).unwrap();
    let korean = RenderContext::new().with_language(languages.for_header("ko"));

    let valid = "/orders/42?page=2";
    let json = Some("application/json");
    let body = r#"{"qty":3}"#;
    let invalid = builtin::INVALID_REQUEST.as_str();
    let oversized = r#"{"qty":3,"extra":"private"}"#;
    let too_large = builtin::PAYLOAD_TOO_LARGE.as_str();
    let not_a_path = "The path parameters are not valid.";
    let not_a_query = "The query parameters are not valid.";
    let not_json = "The request body could not be read as JSON.";
    let not_the_format = "The JSON body does not match the expected format.";
    let not_json_type = "Expected a JSON content type.";
    for (uri, content_type, input, status, code, detail) in [
        (
            "/orders/private?page=2",
            json,
            body,
            400,
            invalid,
            not_a_path,
        ),
        (
            "/orders/42?page=private",
            json,
            body,
            400,
            invalid,
            not_a_query,
        ),
        (valid, json, "{private", 400, invalid, not_json),
        (
            valid,
            json,
            r#"{"qty":"private"}"#,
            422,
            invalid,
            not_the_format,
        ),
        (valid, Some("text/plain"), body, 415, invalid, not_json_type),
        (valid, None, body, 415, invalid, not_json_type),
        (
            valid,
            json,
            oversized,
            413,
            too_large,
            "The request body is too large.",
        ),
    ] {
        let case = format!("{uri} {content_type:?} {input}");
        let mut request = Request::post(uri);
        if let Some(content_type) = content_type {
            request = request.header("content-type", content_type);
        }

        let request = request.body(input.to_owned()).unwrap();
        let response = app.clone().oneshot(request.clone()).await.unwrap();
        assert_eq!(response.status(), status, "{case}");
        assert_eq!(
            response.headers()["content-type"],
            "application/problem+json",
            "{case}"
        );
        let error = &response.extensions().get::<ErrorExtension>().unwrap().0;
        assert_eq!(error.code(), code, "{case}");
        assert_eq!(error.kind(), Kind::InvalidArgument, "{case}");
        assert!(!format!("{error:#}").contains("private"), "{case}");
        assert!(
            !json!(error.to_record()).to_string().contains("private"),
            "{case}"
        );

        let mut expected = json!({"code": code, "detail": detail});
        if status == 422 {
            expected["errors"] = json!([{"pointer": "/qty", "code": "validation.type"}]);
        }

        assert_eq!(json_body(response).await.unwrap(), expected, "{case}");

        let translated = korean
            .scope_http(app.clone().oneshot(request))
            .await
            .unwrap();
        assert_eq!(translated.status(), status, "{case}");
        assert_eq!(translated.headers()["content-language"], "ko", "{case}");
        expected["detail"] = json!(match status {
            413 => "요청 본문이 너무 큽니다.",
            415 => "지원하지 않는 콘텐츠 형식입니다.",
            _ => "요청 형식이 올바르지 않습니다.",
        });

        assert_eq!(json_body(translated).await.unwrap(), expected, "{case}");
    }

    let request = Request::post(valid)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "application/json");
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert_eq!(bytes, "[42,2,3]");
}

#[tokio::test]
async fn json_errors_point_to_the_value_or_its_container() {
    type Orders = BTreeMap<String, Vec<Input>>;
    let app = Router::new()
        .route("/", post(|_: Option<Json<Orders>>| async {}))
        .route("/results", post(|_: Json<Vec<Result<Input, ()>>>| async {}));

    for (uri, input, pointer) in [
        (
            "/",
            r#"{"a~/b":[{"qty":1},{"qty":"private"}]}"#,
            "/a~0~1b/1/qty",
        ),
        ("/", r#"{"orders":[{}]}"#, "/orders/0"),
        ("/", r#""private""#, ""),
        ("/results", r#"[{"Ok":{"qty":"private"}}]"#, "/0/Ok/qty"),
        ("/results", r#"["Ok"]"#, "/0"),
    ] {
        let request = Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(input))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 422);
        assert_eq!(
            json_body(response).await.unwrap()["errors"],
            json!([{"pointer": pointer, "code": "validation.type"}]),
            "{input}"
        );
    }
}

#[tokio::test]
async fn long_map_keys_appear_in_json_pointers_but_stay_out_of_logs() {
    let app = Router::new().route("/", post(|_: Json<BTreeMap<String, u32>>| async {}));
    let key = "item".repeat(500);
    let request = Request::post("/")
        .header("content-type", "application/json")
        .body(Body::from(json!({(&key): "private"}).to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 422);

    let error = &response.extensions().get::<ErrorExtension>().unwrap().0;
    let detail = "The JSON body does not match the expected format.";
    assert_eq!(format!("{error:#}"), detail);
    assert_eq!(error.to_record().causes, [detail]);

    assert_eq!(
        json_body(response).await.unwrap()["errors"],
        json!([{"pointer": format!("/{key}"), "code": "validation.type"}])
    );
}

#[tokio::test]
async fn a_misconfigured_path_is_a_server_error() {
    let app = Router::new().route("/{a}/{b}", get(|_: Path<u64>| async { "ok" }));
    let request = Request::get("/1/2").body(Body::empty()).unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 500);

    let error = &response.extensions().get::<ErrorExtension>().unwrap().0;
    assert!(format!("{error:#}").contains("`Path`"));

    assert_eq!(
        json_body(response).await.unwrap(),
        json!({"code": builtin::INTERNAL, "detail": Kind::Internal.default_message()})
    );
}

#[tokio::test]
async fn optional_extractors_accept_absence_but_reject_bad_values() {
    async fn handler(id: Option<Path<u32>>, body: Option<Json<Input>>) -> Json<(u32, u32)> {
        Json((id.map_or(0, |id| *id), body.map_or(0, |input| input.qty)))
    }

    let app = Router::new()
        .route("/orders", post(handler))
        .route("/orders/{id}", post(handler));
    let absent = Request::post("/orders").body(Body::empty()).unwrap();
    let response = app.clone().oneshot(absent).await.unwrap();
    assert_eq!(to_bytes(response.into_body(), 4096).await.unwrap(), "[0,0]");

    for (uri, body, status) in [
        ("/orders/7", r#"{"qty":2}"#, 200),
        ("/orders/bad", r#"{"qty":2}"#, 400),
        ("/orders/7", "{", 400),
    ] {
        let request = Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status, "{uri} {body}");
        let value = json_body(response).await.unwrap();
        if status == 200 {
            assert_eq!(value, json!([7, 2]), "{uri} {body}");
        } else {
            assert_eq!(
                value["code"],
                builtin::INVALID_REQUEST.as_str(),
                "{uri} {body}"
            );
        }
    }
}
