//! Argument conversion and replacement.

use std::{collections::BTreeMap, path::PathBuf};

use kelson_error::Args;
use serde_json::{Value, json};

#[test]
fn keeps_json_types() {
    let mut args = Args::new();
    args.insert("count", &3_u32);
    args.insert("ratio", &0.5_f64);
    args.insert("name", "o-1");
    args.insert("flag", &true);
    args.insert("missing", &None::<u32>);
    args.insert("list", &vec![1, 2]);
    args.insert("path", &PathBuf::from("/tmp/x"));
    args.insert("map", &BTreeMap::from([("a", 1)]));
    args.insert("nan", &f64::NAN);

    assert_eq!(
        serde_json::to_value(&args).unwrap(),
        json!({
            "count": 3, "ratio": 0.5, "name": "o-1", "flag": true, "missing": null,
            "list": [1, 2], "path": "/tmp/x", "map": {"a": 1}, "nan": null
        })
    );
}

// Very deep values would push a response over the nesting limit of `kelson-jsonrpc`.
#[test]
fn values_nested_too_deeply_become_json_text() {
    // Alternates objects and arrays around an empty array, which counts as a level.
    let nested = |depth| {
        (1..depth).fold(json!([]), |value, level| match level % 2 {
            0 => json!([value]),
            _ => json!({"next": value}),
        })
    };

    let mut args = Args::new();

    args.insert("kept", &nested(64));
    args.insert("flattened", &nested(65));

    assert_eq!(args.get("kept"), Some(&nested(64)));
    assert_eq!(
        args.get("flattened"),
        Some(&Value::String(nested(65).to_string()))
    );
}

#[test]
fn replacement_does_not_leave_stale_values() {
    let mut args = Args::new();
    args.insert("id", &1);
    args.insert("id", &2);
    assert_eq!(args.len(), 1);
    assert_eq!(args.get("id"), Some(&json!(2)));

    args.insert("id", &None::<u32>);
    assert_eq!(args.len(), 1);
    assert_eq!(args.get("id"), Some(&Value::Null));

    args.insert("id", &42);
    args.insert("id", &BTreeMap::from([([1, 2], "invalid JSON key")]));
    assert!(args.is_empty());
}
