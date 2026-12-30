use thiserror::Error;

/// Local codec failure. Peer errors arrive as [`Message::Failure`](crate::Message::Failure).
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[non_exhaustive]
pub enum CodecError {
    /// The input or output exceeds the message limit, [`MAX_MESSAGE_SIZE`](crate::MAX_MESSAGE_SIZE)
    /// unless configured with [`MessageLimit`](crate::MessageLimit).
    #[error("JSON-RPC message exceeds the configured size limit")]
    TooLarge,
    /// The input could not be parsed as JSON.
    #[error("invalid JSON")]
    InvalidJson,
    /// The fields do not describe one supported JSON-RPC message, or content does not serialize
    /// into one or does not match the type that it is parsed as.
    #[error("invalid JSON-RPC 2.0 message")]
    InvalidMessage,
}
