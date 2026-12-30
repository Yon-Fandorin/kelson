//! Estimates how much memory queued messages and parsed JSON values occupy.

use serde_json::Value;

use crate::{Id, Incoming, Message, RawJson};

// What parsed values hold beyond their slots and text. A `serde_json` vector makes room for four
// values at its first one, a map makes room for eleven entries, and each entry has a name of its
// own.
const ARRAY_BYTES: usize = 3 * size_of::<Value>();
const MAP_BYTES: usize = 512;
const ENTRY_BYTES: usize = 64;

// Incoming messages keep their params as JSON text.
pub fn incoming_bytes(message: &Incoming) -> usize {
    let held = match message {
        Incoming::Request { id, method, params } => {
            id_bytes(id) + call_bytes(method, params.as_ref())
        },
        Incoming::Notification { method, params } => call_bytes(method, params.as_ref()),
    };

    size_of::<Incoming>() + held
}

fn call_bytes(method: &str, params: Option<&RawJson>) -> usize {
    method.len() + params.map_or(0, |params| params.get().len())
}

// For a refusal the error data estimate includes the parsed object, and the ID counts as JSON.
pub fn message_bytes(message: &Message) -> usize {
    let held = match message {
        Message::Request { id, method, params } => {
            id_bytes(id) + call_bytes(method, params.as_ref())
        },
        Message::Notification { method, params } => call_bytes(method, params.as_ref()),
        Message::Success { id, result } => id_bytes(id) + result.get().len(),
        Message::Failure { id, error } => {
            encoded_id_bytes(id) + error.message.len() + error.data.as_ref().map_or(0, value_bytes)
        },
    };

    size_of::<Message>() + held
}

// The parser limits how deep a value can nest, so the recursion is bounded.
pub fn value_bytes(value: &Value) -> usize {
    let held = match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 0,
        Value::String(text) => text.len(),
        Value::Array(items) if items.is_empty() => 0,
        Value::Array(items) => ARRAY_BYTES + items.iter().map(value_bytes).sum::<usize>(),
        Value::Object(fields) if fields.is_empty() => 0,
        Value::Object(fields) => {
            let entries: usize = fields
                .iter()
                .map(|(name, value)| ENTRY_BYTES + name.len() + value_bytes(value))
                .sum();

            MAP_BYTES + entries
        },
    };

    size_of::<Value>() + held
}

fn id_bytes(id: &Id) -> usize {
    match id {
        Id::String(id) => id.len(),
        Id::Number(_) | Id::Null => 0,
    }
}

// A refusal waits encoded. Count JSON escapes without allocating a second copy of the ID.
fn encoded_id_bytes(id: &Id) -> usize {
    let Id::String(text) = id else {
        return 0;
    };

    text.bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' | b'\x08' | b'\x0c' => 2,
            0..=31 => 6,
            _ => 1,
        })
        .sum()
}
