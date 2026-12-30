//! Builds cancellation notifications and refusals on behalf of the connection.

use kelson_error::{Error, Kind, RenderContext, Renderer};
use serde_json::json;

use crate::{CodecError, Id, JsonRpcError, Message, RawJson, extension};

pub fn cancellation(id: &Id) -> Result<Message, CodecError> {
    Ok(Message::Notification {
        method: extension::CANCEL.into(),
        params: Some(RawJson::new(&json!({"id": id}))?),
    })
}

// Returns kelson's error for a request that cannot reach the application. A full queue yields
// `Kind::ResourceExhausted`, the gRPC status that tonic uses to shed load. A kelson caller may
// retry the request.
pub fn refusal(id: Id, kind: Kind) -> Message {
    let cause = Error::from_kind(kind);
    let error = JsonRpcError::render(&Renderer::new(), &cause, &RenderContext::new());

    Message::Failure { id, error }
}
