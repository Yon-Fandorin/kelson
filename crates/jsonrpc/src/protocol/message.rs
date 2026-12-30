use std::fmt;

use super::id::Id;
use crate::{JsonRpcError, RawJson};

pub const VERSION: &str = "2.0";

/// One JSON-RPC 2.0 message. Either peer can initiate a request.
///
/// Parameters may be omitted or supplied as an object or array. Method names
/// beginning with `rpc.` are reserved for protocol extensions.
///
/// Params and results stay unparsed [`RawJson`] until you ask for a type. Read a request or
/// notification as your own enum with [`Self::parse`], and build one with [`Self::request`] and
/// [`Self::notification`].
///
/// `Debug` output can reach logs, so it shows only the variant, the ID, the
/// method name and the code of an error. It omits `params`, `result` and the
/// error's `message` and `data`, which can hold passwords and tokens, and ends
/// with `..` in their place. IDs and method names are shown as they are, so
/// keep secrets out of them. To see the content, print [`RawJson::get`] or the
/// fields of the error.
#[derive(Clone, PartialEq)]
pub enum Message {
    /// Call that expects a response.
    Request {
        /// Identifier the response must echo.
        id: Id,
        /// Method to invoke.
        method: String,
        /// Named or positional arguments.
        params: Option<RawJson>,
    },
    /// Call that the recipient must not answer, even on failure.
    Notification {
        /// Method to invoke.
        method: String,
        /// Named or positional arguments.
        params: Option<RawJson>,
    },
    /// Successful response.
    Success {
        /// Identifier copied from the request.
        id: Id,
        /// Returned value, including JSON null.
        result: RawJson,
    },
    /// Failed response.
    Failure {
        /// Request identifier, or [`Id::Null`] if it could not be read.
        id: Id,
        /// Protocol or application error reported by the responder.
        error: JsonRpcError,
    },
}

/// A peer request or notification delivered by a connection or call stream.
///
/// The connection matches responses to outgoing calls separately. Use [`Self::parse`] to
/// read the method and params as your own enum. As with [`Message`], `Debug` shows the
/// method and any request ID but omits the params.
#[derive(Clone, PartialEq)]
pub enum Incoming {
    /// Call that expects a response.
    Request {
        /// Identifier the response must echo.
        id: Id,
        /// Method to invoke.
        method: String,
        /// Named or positional arguments.
        params: Option<RawJson>,
    },
    /// Call that the recipient must not answer, even on failure.
    Notification {
        /// Method to invoke.
        method: String,
        /// Named or positional arguments.
        params: Option<RawJson>,
    },
}

/// Converts a request or notification for a handler that takes [`Incoming`].
///
/// You can test the handler with [`Message::request`] or pass it a message from the codec.
///
/// ```
/// use kelson_jsonrpc::{Id, Incoming, Message, decode, serde_json::json};
///
/// fn handle(call: Incoming) -> Option<Id> {
///     match call {
///         Incoming::Request { id, .. } => Some(id),
///         Incoming::Notification { .. } => None,
///     }
/// }
///
/// let id = Id::Number(7.into());
/// let request = Message::request(id.clone(), &json!({"method": "ping"})).unwrap();
/// assert_eq!(handle(Incoming::try_from(request).unwrap()), Some(id));
///
/// let note = decode(br#"{"jsonrpc":"2.0","method":"ready"}"#).unwrap();
/// assert_eq!(handle(Incoming::try_from(note).unwrap()), None);
/// ```
impl TryFrom<Message> for Incoming {
    type Error = Message;

    /// Moves the method, params and any request ID into [`Incoming`].
    ///
    /// # Errors
    ///
    /// Returns the original message unchanged if it is a response.
    fn try_from(message: Message) -> Result<Self, Self::Error> {
        match message {
            Message::Request { id, method, params } => Ok(Self::Request { id, method, params }),
            Message::Notification { method, params } => Ok(Self::Notification { method, params }),
            Message::Success { .. } | Message::Failure { .. } => Err(message),
        }
    }
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request { id, method, .. } => debug_request(f, id, method),
            Self::Notification { method, .. } => debug_notification(f, method),
            Self::Success { id, .. } => f
                .debug_struct("Success")
                .field("id", id)
                .finish_non_exhaustive(),
            Self::Failure { id, error } => f
                .debug_struct("Failure")
                .field("id", id)
                .field("code", &error.code)
                .finish_non_exhaustive(),
        }
    }
}

impl fmt::Debug for Incoming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request { id, method, .. } => debug_request(f, id, method),
            Self::Notification { method, .. } => debug_notification(f, method),
        }
    }
}

fn debug_request(f: &mut fmt::Formatter<'_>, id: &Id, method: &str) -> fmt::Result {
    f.debug_struct("Request")
        .field("id", id)
        .field("method", &method)
        .finish_non_exhaustive()
}

fn debug_notification(f: &mut fmt::Formatter<'_>, method: &str) -> fmt::Result {
    f.debug_struct("Notification")
        .field("method", &method)
        .finish_non_exhaustive()
}

pub fn valid_params(params: &Option<RawJson>) -> bool {
    // The text of a value starts without whitespace.
    params
        .as_ref()
        .is_none_or(|params| params.get().starts_with(['{', '[']))
}
