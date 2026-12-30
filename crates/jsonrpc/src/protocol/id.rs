use serde::Serialize;
use serde_json::{Number, Value};

use crate::CodecError;

/// Request identifier that correlates requests with responses. Use a string or an integer for new
/// calls.
///
/// A request with an explicit null ID still needs a reply. Only notifications
/// omit the ID. Numeric IDs must fit in an `i64` or `u64` without rounding.
/// Use `object.get("id").map(Id::try_from).transpose()` to distinguish a missing
/// ID from an explicit null in a [JSON value](Value).
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Id {
    /// Case-sensitive string, distinct from a number with the same digits.
    String(String),
    /// JSON integer. Use `0` for zero. The codec rejects `-0`.
    Number(Number),
    /// Explicit null, or an unknown ID in an error response.
    Null,
}

impl TryFrom<Value> for Id {
    type Error = CodecError;

    /// Takes an ID from a JSON value.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::InvalidMessage`] unless the value is a string, null or
    /// an integer in `i64::MIN..=u64::MAX`. Fractions, exponents and `-0` are invalid.
    fn try_from(value: Value) -> Result<Self, Self::Error> {
        match value {
            Value::String(text) => Ok(Self::String(text)),
            Value::Number(number) if valid_id_number(&number) => Ok(Self::Number(number)),
            Value::Null => Ok(Self::Null),
            _ => Err(CodecError::InvalidMessage),
        }
    }
}

impl TryFrom<&Value> for Id {
    type Error = CodecError;

    /// Copies an ID from a borrowed JSON value.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::InvalidMessage`] under the same conditions as the owned conversion.
    fn try_from(value: &Value) -> Result<Self, Self::Error> {
        match value {
            Value::Array(_) | Value::Object(_) => Err(CodecError::InvalidMessage),
            value => value.clone().try_into(),
        }
    }
}

pub fn valid_id_number(number: &Number) -> bool {
    // With arbitrary_precision, -0 passes is_i64 but decodes as a non-integer.
    number.is_u64() || number.as_i64().is_some_and(|value| value < 0)
}
