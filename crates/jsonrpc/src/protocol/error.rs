use crate::JsonRpcError;

/// Standard JSON-RPC failure. Convert one with `.into()` for
/// [`Message::Failure`](crate::Message::Failure).
///
/// For application failures, use [`JsonRpcError::render`] instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtocolError {
    /// The input was not valid JSON.
    ParseError,
    /// The JSON value was not a valid request.
    InvalidRequest,
    /// The requested method is unavailable.
    MethodNotFound,
    /// The arguments did not match the method.
    InvalidParams,
    /// The JSON-RPC implementation failed.
    InternalError,
}

impl From<ProtocolError> for JsonRpcError {
    fn from(error: ProtocolError) -> Self {
        let (code, message) = match error {
            ProtocolError::ParseError => (-32700, "Parse error"),
            ProtocolError::InvalidRequest => (-32600, "Invalid Request"),
            ProtocolError::MethodNotFound => (-32601, "Method not found"),
            ProtocolError::InvalidParams => (-32602, "Invalid params"),
            ProtocolError::InternalError => (-32603, "Internal error"),
        };

        Self {
            code,
            message: message.to_owned(),
            data: None,
        }
    }
}
