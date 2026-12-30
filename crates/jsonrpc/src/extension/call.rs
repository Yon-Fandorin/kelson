use serde::Serialize;

use crate::{CodecError, Id, Message, RawJson, protocol::valid_id_number};

/// Notification that carries a progress item for an in-flight call.
pub const PROGRESS: &str = "kelson/progress";

/// Notification that asks the peer to cancel a request.
pub const CANCEL: &str = "kelson/cancel";

/// Builds a streaming reply item. Send the final response with the same ID.
///
/// # Errors
///
/// Returns [`CodecError::InvalidMessage`] if the numeric ID is invalid, or if `item` does not
/// serialize to JSON or nests too deep for the message.
pub fn progress(id: &Id, item: impl Serialize) -> Result<Message, CodecError> {
    if let Id::Number(number) = id
        && !valid_id_number(number)
    {
        return Err(CodecError::InvalidMessage);
    }

    let params = RawJson::new(&Progress { id, item })?;

    Ok(Message::Notification {
        method: PROGRESS.into(),
        params: Some(params),
    })
}

// Params of [`PROGRESS`].
#[derive(Serialize)]
struct Progress<'a, T> {
    id: &'a Id,
    item: T,
}
