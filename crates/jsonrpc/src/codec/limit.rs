use thiserror::Error;

use super::{decode as decoder, encode as encoder, error::CodecError};
use crate::Message;

/// Default size limit of one JSON message in bytes, excluding transport framing.
/// [`MessageLimit::default`] uses this value.
pub const MAX_MESSAGE_SIZE: usize = 4 * 1024 * 1024;

// Largest accepted limit. It leaves room for transport buffers within the largest possible
// allocation.
const MAX_LIMIT: usize = (usize::MAX >> 1) - 128 * 1024;

/// Size limit of one JSON message in bytes. Use the same limit for encoding and decoding;
/// standalone NDJSON readers and writers are configured separately. The default is
/// [`MAX_MESSAGE_SIZE`].
///
/// Incoming messages count the bytes of the received JSON, including
/// whitespace. Outgoing messages count the serialized JSON. Neither counts
/// transport framing. A message of exactly the limit is accepted. Give both
/// ends of a connection the same limit, or the side with the smaller limit
/// rejects larger messages from the other.
///
/// ```
/// use kelson_jsonrpc::{Message, MessageLimit};
///
/// let limit = MessageLimit::new(64).unwrap();
/// let note = Message::Notification { method: "ready".into(), params: None };
/// let text = limit.encode(&note).unwrap();
/// assert_eq!(limit.decode(text.as_bytes()).unwrap(), note);
/// assert!(MessageLimit::new(16).unwrap().encode(&note).is_err());
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct MessageLimit(usize);

impl MessageLimit {
    /// Validates a limit in bytes.
    ///
    /// Small limits are valid even when no JSON-RPC message fits. The range
    /// check does not guarantee that the memory is available, so choose a
    /// limit that suits the number of connections.
    ///
    /// # Errors
    ///
    /// Accepts byte counts from 1 through `isize::MAX as usize - 128 * 1024`,
    /// inclusive, and returns [`InvalidMessageLimit`] otherwise. Zero does not
    /// mean unlimited.
    pub fn new(bytes: usize) -> Result<Self, InvalidMessageLimit> {
        if (1..=MAX_LIMIT).contains(&bytes) {
            Ok(Self(bytes))
        } else {
            Err(InvalidMessageLimit)
        }
    }

    /// Returns the limit in bytes.
    pub const fn get(self) -> usize {
        self.0
    }

    /// Reads one complete message within this limit, like [`decode`].
    ///
    /// # Errors
    ///
    /// Returns the errors of [`decode`], with [`CodecError::TooLarge`] for
    /// input over this limit.
    pub fn decode(self, bytes: &[u8]) -> Result<Message, CodecError> {
        decoder::decode_within(bytes, self.0, false)
    }

    /// Reads one complete message within this limit like [`Self::decode`], but also accepts one
    /// without the `jsonrpc` member. Every other check stays, and a member other than `"2.0"`,
    /// `null` included, is still refused.
    ///
    /// JSON-RPC 2.0 requires the member, so use this only for a peer that leaves it out.
    ///
    /// ```
    /// use kelson_jsonrpc::{CodecError, Message, MessageLimit};
    ///
    /// let limit = MessageLimit::default();
    /// let note = Message::Notification { method: "ready".into(), params: None };
    /// let bytes = br#"{"method":"ready"}"#;
    /// assert_eq!(limit.decode_lenient(bytes), Ok(note));
    /// assert_eq!(limit.decode(bytes), Err(CodecError::InvalidMessage));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::decode`].
    pub fn decode_lenient(self, bytes: &[u8]) -> Result<Message, CodecError> {
        decoder::decode_within(bytes, self.0, true)
    }

    /// Writes one compact message within this limit, like [`encode`].
    ///
    /// # Errors
    ///
    /// Returns the errors of [`encode`], with [`CodecError::TooLarge`] for
    /// output over this limit.
    pub fn encode(self, message: &Message) -> Result<String, CodecError> {
        encoder::encode_within(message, self.0)
    }
}

impl Default for MessageLimit {
    fn default() -> Self {
        Self(MAX_MESSAGE_SIZE)
    }
}

/// Message limit outside the supported range.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("a message limit must be at least 1 byte and at most {MAX_LIMIT} bytes")]
#[non_exhaustive]
pub struct InvalidMessageLimit;

/// Reads one complete message, ignoring unknown envelope fields.
///
/// # Errors
///
/// Returns [`CodecError`] for input over [`MAX_MESSAGE_SIZE`], malformed JSON,
/// repeated protocol fields or an invalid message. Numeric IDs must be
/// integers in the range `i64::MIN..=u64::MAX`. Write zero as `0`, without a
/// sign. Use [`MessageLimit::decode`] for another limit.
pub fn decode(bytes: &[u8]) -> Result<Message, CodecError> {
    MessageLimit::default().decode(bytes)
}

/// Writes one compact JSON message without a trailing newline.
///
/// # Errors
///
/// Returns [`CodecError`] for unsupported IDs or parameters, error data that
/// [`RawJson::new`](crate::RawJson::new) refuses, more than 127 nested objects
/// and arrays including the envelope, or output exceeding [`MAX_MESSAGE_SIZE`].
/// Use [`MessageLimit::encode`] for another limit.
pub fn encode(message: &Message) -> Result<String, CodecError> {
    MessageLimit::default().encode(message)
}
