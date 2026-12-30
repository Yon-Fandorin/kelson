use kelson::Context;
use kelson_jsonrpc::{
    Incoming, JsonRpcError, ProtocolError,
    serde::{Deserialize, Serialize},
};

/// Requests that the server answers. The variant names are the method names, and their fields
/// are the params.
#[derive(Deserialize)]
#[serde(
    crate = "kelson_jsonrpc::serde",
    tag = "method",
    content = "params",
    rename_all = "snake_case"
)]
enum Request {
    Status,
}

/// Result of `status`.
#[derive(Serialize)]
#[serde(crate = "kelson_jsonrpc::serde")]
pub struct Status<'a> {
    name: &'a str,
}

/// Handles a peer request or notification. The server replies only to requests.
///
/// # Errors
///
/// Returns a protocol error for an unknown method or invalid parameters.
pub async fn handle(cx: &Context, message: Incoming) -> Result<Status<'_>, JsonRpcError> {
    match message.parse() {
        Ok(Some(Request::Status)) => Ok(Status { name: cx.name() }),
        Ok(None) => Err(ProtocolError::MethodNotFound.into()),
        Err(_) => Err(ProtocolError::InvalidParams.into()),
    }
}
