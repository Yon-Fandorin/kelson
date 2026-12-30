use std::{fmt, marker::PhantomData, str};

use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, Visitor, value::MapAccessDeserializer},
};
use serde_json::{Value, value::RawValue};

use super::error::CodecError;
use crate::{
    Id, JsonRpcError, Message,
    parsed::Parsed,
    protocol::{VERSION, valid_params},
    raw_json,
};

// With `allow_missing_jsonrpc`, a message can leave out the `jsonrpc` member.
pub fn decode_within(
    bytes: &[u8],
    limit: usize,
    allow_missing_jsonrpc: bool,
) -> Result<Message, CodecError> {
    if bytes.len() > limit {
        return Err(CodecError::TooLarge);
    }

    let text = str::from_utf8(bytes).map_err(|_| CodecError::InvalidJson)?;
    // The first pass checks what the second one, which keeps params and results as text, skips.
    let incoming = serde_json::from_str::<CheckedContent>(text)
        .and_then(|_| serde_json::from_str::<Object<Incoming>>(text))
        .map_err(|_| {
            // Field order determines which type, number range or nesting error
            // appears first. Check the whole input for syntax errors separately.
            if serde_json::from_str::<IgnoredAny>(text).is_ok() {
                CodecError::InvalidMessage
            } else {
                CodecError::InvalidJson
            }
        })?;

    incoming.0.into_message(allow_missing_jsonrpc)
}

// Params and results, read as `Value` would read them. Their nesting counts the envelope, so
// `serde_json` stops them at the limit of one message.
#[derive(Deserialize)]
struct CheckedContent {
    #[serde(rename = "params")]
    _params: Option<Parsed>,
    #[serde(rename = "result")]
    _result: Option<Parsed>,
}

// The members of a message as they arrive. `present` keeps an explicit null apart from a
// missing member, and serde rejects a repeated one.
#[derive(Deserialize)]
struct Incoming {
    #[serde(default, deserialize_with = "present")]
    jsonrpc: Option<String>,
    #[serde(default, deserialize_with = "present")]
    id: Option<IncomingId>,
    #[serde(default, deserialize_with = "present")]
    method: Option<String>,
    #[serde(default, deserialize_with = "present")]
    params: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "present")]
    result: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "present")]
    error: Option<Object<IncomingError>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum IncomingId {
    String(String),
    Unsigned(u64),
    Signed(i64),
    Null,
}

#[derive(Deserialize)]
struct IncomingError {
    code: i64,
    message: String,
    #[serde(default, deserialize_with = "present")]
    data: Option<Value>,
}

impl Incoming {
    fn into_message(self, allow_missing_jsonrpc: bool) -> Result<Message, CodecError> {
        let params = self.params.map(raw_json::from_checked);
        let result = self.result.map(raw_json::from_checked);
        let version_accepted = self
            .jsonrpc
            .map_or(allow_missing_jsonrpc, |version| version == VERSION);
        if !version_accepted || !valid_params(&params) {
            return Err(CodecError::InvalidMessage);
        }

        let id = match self.id {
            None => None,
            Some(IncomingId::String(text)) => Some(Id::String(text)),
            Some(IncomingId::Unsigned(number)) => Some(Id::Number(number.into())),
            Some(IncomingId::Signed(number)) => Some(Id::Number(number.into())),
            Some(IncomingId::Null) => Some(Id::Null),
        };

        match (id, self.method, params, result, self.error) {
            (Some(id), Some(method), params, None, None) => {
                Ok(Message::Request { id, method, params })
            },
            (None, Some(method), params, None, None) => {
                Ok(Message::Notification { method, params })
            },
            (Some(id), None, None, Some(result), None) => Ok(Message::Success { id, result }),
            (Some(id), None, None, None, Some(Object(error))) => Ok(Message::Failure {
                id,
                error: JsonRpcError {
                    code: error.code,
                    message: error.message,
                    data: error.data,
                },
            }),
            _ => Err(CodecError::InvalidMessage),
        }
    }
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

// Derived structs also accept positional arrays. JSON-RPC requires objects
// for both the message and its error member.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = Object<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map)).map(Object)
    }
}
