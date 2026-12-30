//! Checks the table supplied to `Config::parsed_file`.

use figment::value::{Dict, Value};
use serde::Serialize;

use super::{depth::exceeds_depth, key::format_key, key_order::in_key_order};
use crate::{Diagnostic, diagnostic};

pub fn table(origin: &str, settings: impl Serialize) -> Result<Dict, Diagnostic> {
    let mut values = match Value::serialize(settings) {
        Ok(Value::Dict(_, fields)) => fields,
        // A parser gives this for a file that holds nothing.
        Ok(Value::Empty(..)) => Dict::new(),
        Ok(_) => return Err(diagnostic::new(origin, "", "expected a table of settings")),
        Err(_) => return Err(diagnostic::new(origin, "", "cannot serialize settings")),
    };

    let mut path = Vec::new();
    if in_key_order(&mut values).any(|(key, value)| is_too_deep(key, value, &mut path)) {
        let key = format_key(path.iter().map(String::as_str));
        return Err(diagnostic::new(origin, key, "settings nested too deeply"));
    }

    Ok(values)
}

// Tells whether the value at `key` nests deeper than a file may, and leaves the path to the
// first such value in `path`.
fn is_too_deep(key: &str, value: &mut Value, path: &mut Vec<String>) -> bool {
    path.push(key.to_owned());
    let too_deep = exceeds_depth(path, matches!(value, Value::Array(..)))
        || match value {
            Value::Dict(_, fields) => {
                in_key_order(fields).any(|(key, value)| is_too_deep(key, value, path))
            },
            Value::Array(_, items) => items
                .iter_mut()
                .enumerate()
                .any(|(index, value)| is_too_deep(&index.to_string(), value, path)),
            _ => false,
        };

    if !too_deep {
        path.pop();
    }

    too_deep
}
