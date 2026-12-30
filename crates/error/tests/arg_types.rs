//! Arguments keep their JSON types in HTTP responses and typed reads.

#![cfg(feature = "derive")]

use kelson_error::{
    Error, RenderContext, Renderer, ResponseField, Violations,
    serde_json::{self, Value, json},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Limits {
    max: u32,
    zones: Vec<Vec<String>>,
    note: Option<String>,
}

#[derive(Debug, Error)]
enum ShipError {
    #[error(FailedPrecondition, "shipment blocked")]
    Blocked {
        retryable: bool,
        items: Vec<u32>,
        limits: Limits,
        gaps: Vec<Option<u32>>,
        owner: Option<String>,
        note: Option<String>,
        previous: Value,
        big: u64,
        low: i64,
        ratio: f64,
    },
}

// The caller's view of `ShipError`, with the same field types.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "code", content = "args")]
enum Received {
    #[serde(rename = "ship.blocked")]
    Blocked {
        retryable: bool,
        items: Vec<u32>,
        limits: Limits,
        gaps: Vec<Option<u32>>,
        owner: Option<String>,
        note: Option<String>,
        previous: Value,
        big: u64,
        low: i64,
        ratio: f64,
    },
}

#[test]
fn http_bodies_decode_every_argument_type() {
    let renderer = renderer();
    let rendered = renderer.render(&Error::from(blocked()), &RenderContext::new());
    let body = renderer.http_body(&rendered).to_string();

    assert_eq!(serde_json::from_str::<Received>(&body).unwrap(), received());
}

#[test]
fn arg_value_reads_every_argument_as_its_type() {
    let error = Error::from(blocked());

    assert_eq!(error.arg_value("retryable"), Some(true));
    assert_eq!(error.arg_value("items"), Some(vec![1_u32, 2]));
    assert_eq!(error.arg_value("limits"), Some(limits()));
    assert_eq!(error.arg_value("gaps"), Some(vec![Some(1_u32), None]));
    assert_eq!(error.arg_value("owner"), Some(Some("kim".to_owned())));
    assert_eq!(error.arg_value("note"), Some(None::<String>));
    assert_eq!(error.arg_value("previous"), Some(Value::Null));
    assert_eq!(error.arg_value("big"), Some(u64::MAX));
    assert_eq!(error.arg_value("low"), Some(i64::MIN));
    assert_eq!(error.arg_value("ratio"), Some(0.5_f64));
}

#[test]
fn violation_arguments_keep_their_types() {
    let mut violations = Violations::new();
    violations.push_error("/items", Error::from(blocked()));
    let error = violations.finish().unwrap_err();
    let renderer = Renderer::new();
    let rendered = renderer.render(&error, &RenderContext::new());

    let body = renderer.http_body(&rendered);
    assert_eq!(body["errors"][0]["args"], expected_args());
}

fn renderer() -> Renderer {
    Renderer::new().include([ResponseField::Args])
}

fn blocked() -> ShipError {
    ShipError::Blocked {
        retryable: true,
        items: vec![1, 2],
        limits: limits(),
        gaps: vec![Some(1), None],
        owner: Some("kim".to_owned()),
        note: None,
        previous: Value::Null,
        big: u64::MAX,
        low: i64::MIN,
        ratio: 0.5,
    }
}

fn received() -> Received {
    Received::Blocked {
        retryable: true,
        items: vec![1, 2],
        limits: limits(),
        gaps: vec![Some(1), None],
        owner: Some("kim".to_owned()),
        note: None,
        previous: Value::Null,
        big: u64::MAX,
        low: i64::MIN,
        ratio: 0.5,
    }
}

fn limits() -> Limits {
    Limits {
        max: 3,
        zones: vec![vec!["a".to_owned()], Vec::new()],
        note: None,
    }
}

// Returns the members of `args` for `blocked()`.
fn expected_args() -> Value {
    json!({
        "retryable": true,
        "items": [1, 2],
        "limits": {"max": 3, "zones": [["a"], []], "note": null},
        "gaps": [1, null],
        "owner": "kim",
        "note": null,
        "previous": null,
        "big": u64::MAX,
        "low": i64::MIN,
        "ratio": 0.5,
    })
}
