use serde_json::{Value, json};

/// Request that starts one live subscription for a set of topics. A result such
/// as `{"from_seq": 3}` gives the sequence that delivery starts after.
pub const SUBSCRIBE: &str = "kelson/subscribe";

/// Request that ends the connection's current subscription.
pub const UNSUBSCRIBE: &str = "kelson/unsubscribe";

/// Notification that carries a CloudEvent as its parameters.
pub const EVENT: &str = "kelson/event";

/// Notification that acknowledges a processed sequence number. Its parameters carry the
/// sequence as a JSON number, such as `{"seq": 3}`, unlike the string `sequence` field of
/// the event it acknowledges. `Subscription::ack` sends it for you.
pub const ACK: &str = "kelson/ack";

/// Builds the parameters for [`SUBSCRIBE`]. Omit the cursor for live delivery.
#[must_use]
pub fn subscription(topics: &[&str], from_seq: Option<u64>) -> Value {
    let mut params = json!({"topics": topics});
    if let Some(seq) = from_seq {
        params["from_seq"] = Value::from(seq);
    }

    params
}
