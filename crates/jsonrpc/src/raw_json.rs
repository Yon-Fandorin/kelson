use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_json::value::RawValue;

use crate::{
    CodecError,
    nesting::{self, Text},
    parsed::Parsed,
};

/// One JSON value kept as text until you parse it.
///
/// [`Message`](crate::Message) holds params and results in this type, so that a receiver parses
/// them straight into its own types. Build one with [`Self::new`] to put the same JSON into
/// several messages without serializing the value again. It serializes as the value itself, also
/// as a field of your own type.
///
/// Reading one with `serde` refuses what `serde_json` cannot parse into a [`serde_json::Value`],
/// such as a lone surrogate or more than 127 nested objects and arrays. Without `serde_json`'s
/// `arbitrary_precision` feature, this also excludes numbers such as `1e400`.
/// As with `serde_json`'s `RawValue`, it cannot be read inside an `untagged` or internally
/// tagged enum, under `flatten`, or from an adjacently tagged enum whose content comes before
/// its tag.
///
/// Two values are equal when their text is the same, so the same data written with other spacing
/// or another order of keys is unequal. `Debug` output can reach logs, so it leaves the text out.
/// To see it, print [`Self::get`]. The default is `null`.
///
/// ```
/// use kelson_jsonrpc::RawJson;
///
/// # fn main() -> Result<(), kelson_jsonrpc::CodecError> {
/// let items = RawJson::new(&["a", "b"])?;
/// assert_eq!(items.get(), r#"["a","b"]"#);
/// assert_eq!(items.parse::<Vec<String>>()?, ["a", "b"]);
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default, Serialize)]
#[serde(transparent)]
pub struct RawJson(Box<RawValue>);

impl RawJson {
    /// Serializes `value` once.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::InvalidMessage`] if `value` does not serialize to JSON, nests more
    /// than 126 objects and arrays, which is too deep for any message, holds a `RawValue` whose
    /// text `serde_json` cannot parse into a [`serde_json::Value`], or holds an object whose first
    /// key is the one that `serde_json` reserves (see the [crate documentation](crate)).
    pub fn new<T: Serialize + ?Sized>(value: &T) -> Result<Self, CodecError> {
        let mut bytes = Vec::new();
        // The envelope of a message is one more level.
        nesting::write(&mut bytes, value, nesting::MAX_DEPTH - 1, Text::Unchecked)
            .map_err(|_| CodecError::InvalidMessage)?;
        let text = String::from_utf8(bytes).map_err(|_| CodecError::InvalidMessage)?;

        RawValue::from_string(text)
            .map(Self)
            .map_err(|_| CodecError::InvalidMessage)
    }

    /// Returns the JSON text.
    #[must_use]
    pub fn get(&self) -> &str {
        self.0.get()
    }

    /// Parses the value as `T`, which can borrow from the text.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::InvalidMessage`] if the value does not match `T`. The error leaves
    /// out the message of `serde`, which can quote the content. To see it, parse [`Self::get`]
    /// with `serde_json`.
    pub fn parse<'a, T: Deserialize<'a>>(&'a self) -> Result<T, CodecError> {
        serde_json::from_str(self.get()).map_err(|_| CodecError::InvalidMessage)
    }
}

impl<'de> Deserialize<'de> for RawJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<RawValue>::deserialize(deserializer)?;
        // A peer refuses what keeping the text does not check.
        serde_json::from_str::<Parsed>(raw.get()).map_err(D::Error::custom)?;

        Ok(Self(raw))
    }
}

impl PartialEq for RawJson {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl Eq for RawJson {}

impl fmt::Debug for RawJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawJson").finish_non_exhaustive()
    }
}

// Wraps text that the caller has read as `Parsed` or checked while writing.
pub fn from_checked(raw: Box<RawValue>) -> RawJson {
    RawJson(raw)
}
