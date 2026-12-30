//! JSON-RPC preserves argument types through serialization and restoration.

use kelson_error::{
    Error, RenderContext, Renderer, ResponseField, Violations,
    serde_json::{self, Value, json},
};
use kelson_jsonrpc::{JsonRpcError, RemoteError};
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
    #[error(NotFound, "no note")]
    Unnoted { note: Option<String> },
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
    #[serde(rename = "ship.unnoted")]
    Unnoted { note: Option<String> },
}

#[test]
fn json_rpc_errors_restore_every_argument_type() {
    let error = Error::from(blocked());
    let rpc = JsonRpcError::render(&renderer(), &error, &RenderContext::new());

    // Send the object through text, as a peer receives it.
    let text = serde_json::to_string(&rpc).unwrap();
    let rpc: JsonRpcError = serde_json::from_str(&text).unwrap();

    assert_eq!(RemoteError::kelson(rpc).restore(), Some(received()));
}

#[test]
fn a_variant_whose_only_argument_is_absent_still_restores() {
    let error = Error::from(ShipError::Unnoted { note: None });
    let rpc = JsonRpcError::render(&renderer(), &error, &RenderContext::new());

    assert_eq!(
        RemoteError::kelson(rpc).restore(),
        Some(Received::Unnoted { note: None })
    );
}

#[test]
fn violation_arguments_keep_their_types() {
    let mut violations = Violations::new();
    violations.push_error("/items", Error::from(blocked()));
    let error = violations.finish().unwrap_err();
    let renderer = Renderer::new();
    let rendered = renderer.render(&error, &RenderContext::new());

    let data = JsonRpcError::from_rendered(&renderer, &rendered)
        .data
        .unwrap();
    assert_eq!(data["errors"][0]["args"], expected_args());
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
