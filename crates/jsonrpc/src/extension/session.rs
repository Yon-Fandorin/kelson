use serde_json::{Value, json};

/// Method that negotiates version and capabilities.
pub const INITIALIZE: &str = "initialize";

/// Request that records contact with a connected peer.
pub const PING: &str = "kelson/ping";

/// Builds version 1 parameters or a result. Add application fields such
/// as `locale` or `session_id` before sending.
#[must_use]
pub fn initialize() -> Value {
    json!({"version": 1, "capabilities": {"kelson": true}})
}

/// Checks both version and explicit capability on a request or result.
#[must_use]
pub fn supports_kelson(value: &Value) -> bool {
    value.get("version").and_then(Value::as_u64) == Some(1)
        && value
            .pointer("/capabilities/kelson")
            .and_then(Value::as_bool)
            == Some(true)
}
