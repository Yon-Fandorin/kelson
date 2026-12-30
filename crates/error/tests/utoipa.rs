//! The OpenAPI response matches the Problem Details that axum sends.

#![cfg(test)]
#![cfg(all(feature = "utoipa", feature = "axum"))]

use std::collections::BTreeSet;

use axum::body::to_bytes;
use kelson_error::{
    __private::with_renderer, Error, Kind, Problem, RenderContext, Renderer, ResponseField,
    Violation, Violations,
};
use serde_json::{Value, json};
use utoipa::{OpenApi, ToSchema};

#[utoipa::path(
    post, path = "/orders",
    responses((status = 400, body = Problem, content_type = "application/problem+json"))
)]
async fn create_order() -> Error {
    let mut violations = Violations::new();
    violations.push(Violation::new("/name", "order.required"));
    violations.push_error(
        "/qty",
        Error::new(Kind::InvalidArgument, "order.too_many")
            .with_public_message("Too many items.")
            .arg("max", 10),
    );

    Error::from(violations).with_help("Check the order.")
}

#[derive(OpenApi)]
#[openapi(paths(create_order))]
struct Api;

#[tokio::test]
async fn problem_schema_matches_minimal_and_full_responses() {
    let api = serde_json::to_value(Api::openapi()).unwrap();
    let content = &api["paths"]["/orders"]["post"]["responses"]["400"]["content"];
    let schema = &content["application/problem+json"]["schema"];
    assert_eq!(schema["$ref"], "#/components/schemas/KelsonErrorProblem");

    let invalid = Error::from_kind(Kind::InvalidArgument);
    let minimal = body(invalid, &RenderContext::new()).await;
    let renderer = Renderer::new().include([
        ResponseField::Status,
        ResponseField::Type,
        ResponseField::Title,
        ResponseField::Kind,
        ResponseField::Help,
        ResponseField::Args,
        ResponseField::TraceId,
    ]);
    let context = with_renderer(RenderContext::new().with_trace_id("abc"), renderer.into());
    let full = body(create_order().await, &context).await;

    let problem = resolve(&api, schema);
    assert_fields(&api, problem, &minimal, &full);
    let fields = &problem["properties"];
    assert_eq!(resolve(&api, &fields["kind"])["enum"], json!(Kind::ALL));
    let items = &resolve(&api, &fields["errors"])["items"];
    let errors = &full["errors"];
    assert_fields(&api, resolve(&api, items), &errors[0], &errors[1]);
}

#[test]
fn app_and_error_kinds_survive_either_registration_order() {
    #[derive(serde::Serialize, ToSchema)]
    #[serde(rename_all = "snake_case")]
    enum Kind {
        Gift,
        Regular,
    }

    #[derive(serde::Serialize, ToSchema)]
    struct Order {
        kind: Kind,
    }

    #[derive(OpenApi)]
    #[openapi(components(schemas(Order, Problem)))]
    struct OrderFirst;

    #[derive(OpenApi)]
    #[openapi(components(schemas(Problem, Order)))]
    struct ProblemFirst;

    for api in [ProblemFirst::openapi(), OrderFirst::openapi()] {
        let api = serde_json::to_value(api).unwrap();
        let schemas = &api["components"]["schemas"];
        let order = &schemas["Order"]["properties"]["kind"];
        let problem = &schemas[Problem::name().as_ref()]["properties"]["kind"];
        assert_eq!(
            resolve(&api, order)["enum"],
            json!([Kind::Gift, Kind::Regular])
        );
        assert_eq!(
            resolve(&api, problem)["enum"],
            json!(kelson_error::Kind::ALL)
        );
    }
}

async fn body(error: Error, context: &RenderContext) -> Value {
    let response = error.into_http_response(context);
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();

    serde_json::from_slice(&bytes).unwrap()
}

fn resolve<'a>(api: &'a Value, schema: &'a Value) -> &'a Value {
    match schema["$ref"].as_str() {
        Some(path) => api.pointer(path.strip_prefix('#').unwrap()).unwrap(),
        None => schema,
    }
}

fn assert_fields(api: &Value, schema: &Value, minimal: &Value, full: &Value) {
    let keys = |value: &Value| {
        value
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>()
    };

    let required: BTreeSet<String> = serde_json::from_value(schema["required"].clone()).unwrap();
    let properties = &schema["properties"];
    assert_eq!(schema["type"], "object");
    assert_eq!(required, keys(minimal));
    assert_eq!(keys(properties), keys(full));

    for body in [minimal, full] {
        for (key, value) in body.as_object().unwrap() {
            let expected = match value {
                Value::String(_) => "string",
                Value::Number(number) if number.is_u64() => "integer",
                Value::Object(_) => "object",
                Value::Array(_) => "array",
                _ => panic!("unexpected {key} value: {value}"),
            };

            assert_eq!(resolve(api, &properties[key])["type"], expected, "{key}");
        }
    }
}
