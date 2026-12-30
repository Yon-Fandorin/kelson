//! Reads a secret without quoting other values in the error.

use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{Error, Unexpected, Visitor},
};

use crate::{EmptySecret, SecretString};

/// Text by which the decoder of `kelson-config` recognizes the error for an empty secret.
pub const EMPTY: &str = "a nonempty secret";

/// The settings decoder treats this newtype name as a request for text. Other formats
/// pass the inner value to the visitor. Deserializers such as the one in `kelson-config`
/// match this name exactly.
pub const NEWTYPE: &str = "kelson_config::SecretString";

impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        decoder.deserialize_newtype_struct(NEWTYPE, SecretVisitor)
    }
}

// Accepts only a string. The `Visitor` defaults for a boolean, a number, and bytes put the value
// in their error, and the default for a character reads it as a string, so those methods are
// replaced. The defaults for narrower numbers and for owned or borrowed data forward to methods
// written here, and the remaining ones report no value.
struct SecretVisitor;

impl SecretVisitor {
    fn reject<E: Error>(self) -> Result<SecretString, E> {
        Err(E::invalid_type(
            Unexpected::Other("a value that is not a string"),
            &self,
        ))
    }
}

impl<'de> Visitor<'de> for SecretVisitor {
    type Value = SecretString;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(
        self,
        decoder: D,
    ) -> Result<Self::Value, D::Error> {
        // Asked for a string, `serde_json` writes the error for a number itself and quotes the
        // number. Asked for any value, it hands the number to the visitor.
        decoder.deserialize_any(self)
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
        SecretString::try_from(text)
            .map_err(|EmptySecret| E::invalid_value(Unexpected::Str(""), &EMPTY))
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<Self::Value, E> {
        self.reject()
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<Self::Value, E> {
        self.reject()
    }

    fn visit_i128<E: Error>(self, _: i128) -> Result<Self::Value, E> {
        self.reject()
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<Self::Value, E> {
        self.reject()
    }

    fn visit_u128<E: Error>(self, _: u128) -> Result<Self::Value, E> {
        self.reject()
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<Self::Value, E> {
        self.reject()
    }

    fn visit_char<E: Error>(self, _: char) -> Result<Self::Value, E> {
        self.reject()
    }

    fn visit_bytes<E: Error>(self, _: &[u8]) -> Result<Self::Value, E> {
        self.reject()
    }
}
