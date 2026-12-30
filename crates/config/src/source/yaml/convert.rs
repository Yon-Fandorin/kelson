use std::ops::Range;

use figment::value::{Dict, Num, Value};
use serde_saphyr::{Location, Spanned};

use super::{
    error::{DUPLICATE_KEY, TOO_DEEP, line_number},
    node::{Entries, Node},
};
use crate::{
    Diagnostic, diagnostic,
    source::{depth::exceeds_depth, key::format_key, lines::Lines},
};

const NUMBER_RANGE: &str = "YAML number out of range";

pub fn settings(entries: Entries, text: &str, origin: &str) -> Result<(Dict, Lines), Diagnostic> {
    let mut path = Vec::new();
    let mut lines = Lines::default();
    let values = mapping(entries, &mut path, &mut lines, text).map_err(|reason| {
        let key = format_key(path.iter().map(String::as_str));
        let mut error = diagnostic::new(origin, key, reason);
        error.line = lines.get(&path);

        error
    })?;

    Ok((values, lines))
}

// Leaves the failing path in place for the file diagnostic.
fn mapping(
    entries: Entries,
    path: &mut Vec<String>,
    lines: &mut Lines,
    text: &str,
) -> Result<Dict, &'static str> {
    let mut fields = Dict::new();
    for (key, node) in entries {
        // `{password:hunter2}` is one key with no value and no colon of its own. What follows
        // the colon in it can be a secret, so the diagnostic of the missing space leaves it out.
        if matches!(node.value, Node::Scalar(Value::Empty(..)))
            && let Some((name, _)) = key.value.split_once(':')
            && !is_quoted(key.defined, text)
            && !has_colon(key.defined, text)
        {
            path.push(name.to_owned());
            lines.child(name.to_owned(), line_number(key.defined));

            return Err("expected a space after the colon");
        }

        path.push(key.value.clone());
        let child = lines.child(key.value.clone(), line_number(key.defined));
        // The parser compares keys as written, so it takes `1` and `"1"` for two keys.
        if fields
            .insert(key.value, value(node, path, child, text)?)
            .is_some()
        {
            return Err(DUPLICATE_KEY);
        }

        path.pop();
    }

    Ok(fields)
}

fn value(
    node: Spanned<Node>,
    path: &mut Vec<String>,
    lines: &mut Lines,
    text: &str,
) -> Result<Value, &'static str> {
    if exceeds_depth(path, matches!(node.value, Node::Sequence(_))) {
        return Err(TOO_DEEP);
    }

    match node.value {
        // The parser gives infinity for a number too large for `f64`, such as `1e999`.
        Node::Scalar(Value::Num(_, Num::F64(number)))
            if number.is_infinite() && !says_infinity(node.defined, text) =>
        {
            Err(NUMBER_RANGE)
        },
        Node::Scalar(value) => Ok(value),
        Node::Sequence(nodes) => {
            let mut items = Vec::new();
            for (position, node) in nodes.into_iter().enumerate() {
                path.push(position.to_string());
                let child = lines.child(position.to_string(), line_number(node.defined));
                items.push(value(node, path, child, text)?);
                path.pop();
            }

            Ok(items.into())
        },
        Node::Mapping(entries) => mapping(entries, path, lines, text).map(Value::from),
    }
}

// Tells whether a colon follows the key at `location`, as in `http://a.com:`.
fn has_colon(location: Location, text: &str) -> bool {
    byte_range(location)
        .and_then(|range| text.get(range.end..))
        .is_some_and(|rest| rest.trim_start().starts_with(':'))
}

// Tells whether the key at `location` is written in quotes, whose span starts at the quote.
fn is_quoted(location: Location, text: &str) -> bool {
    written(location, text).is_some_and(|written| written.starts_with(['\'', '"']))
}

// Tells whether the number at `location` is written as infinity, such as `.inf`.
fn says_infinity(location: Location, text: &str) -> bool {
    written(location, text).is_some_and(|written| written.to_ascii_lowercase().contains("inf"))
}

// Returns the part of `text` that holds the scalar at `location`.
fn written(location: Location, text: &str) -> Option<&str> {
    text.get(byte_range(location)?)
}

fn byte_range(location: Location) -> Option<Range<usize>> {
    let span = location.span();
    let start = usize::try_from(span.byte_offset()?).ok()?;
    let end = start.checked_add(usize::try_from(span.byte_len()?).ok()?)?;

    Some(start..end)
}
