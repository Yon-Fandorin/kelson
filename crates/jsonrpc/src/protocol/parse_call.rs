//! Reads the method and params of an incoming request or notification as one value.

use serde::{
    Deserialize,
    de::{
        self, DeserializeSeed, MapAccess,
        value::{BorrowedStrDeserializer, MapAccessDeserializer},
    },
};

use crate::{CodecError, Incoming, Message, RawJson};

impl Message {
    /// Reads a request or notification as `T`, usually an enum with
    /// `#[serde(tag = "method", content = "params")]`, whose variant names are the method names.
    /// `T` can borrow from the message. A borrowed `&str` cannot represent a JSON string
    /// with escapes such as `\n`. Use `#[serde(borrow)]` with `Cow<'a, str>` for text
    /// the peer chooses.
    ///
    /// Returns `None` if `T` has no variant of this method name, and for a response, which has no
    /// name. So `T` needs no `#[serde(other)]` variant, which would refuse an unknown name that
    /// has params. A variant without content or with only optional fields accepts both omitted
    /// params and `"params": {}`. A variant whose content is an `Option<U>` reads `{}` as
    /// `None` when `U` requires a field. To answer a request, match [`Message::Request`] on the
    /// same message to get its ID.
    ///
    /// ```
    /// use kelson_jsonrpc::{CodecError, decode, serde_json};
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// #[serde(tag = "method", content = "params", rename_all = "snake_case")]
    /// enum Event {
    ///     Closed { session: u32 },
    ///     Reset,
    /// }
    ///
    /// # fn main() -> Result<(), CodecError> {
    /// let message = decode(br#"{"jsonrpc":"2.0","method":"closed","params":{"session":1}}"#)?;
    /// assert!(matches!(message.parse()?, Some(Event::Closed { session: 1 })));
    ///
    /// let message = decode(br#"{"jsonrpc":"2.0","method":"reset","params":{}}"#)?;
    /// assert!(matches!(message.parse()?, Some(Event::Reset)));
    ///
    /// let message = decode(br#"{"jsonrpc":"2.0","method":"renamed"}"#)?;
    /// assert!(message.parse::<Event>()?.is_none());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::InvalidMessage`] if `T` has the method name but the params do not
    /// match it. The error leaves out the message of `serde`, which can quote the content.
    pub fn parse<'a, T: Deserialize<'a>>(&'a self) -> Result<Option<T>, CodecError> {
        match self {
            Self::Request { method, params, .. } | Self::Notification { method, params } => {
                parse(method, params.as_ref())
            },
            Self::Success { .. } | Self::Failure { .. } => Ok(None),
        }
    }
}

impl Incoming {
    /// Reads the method and params as `T`, as [`Message::parse`] does.
    ///
    /// Returns `None` for an unknown method. Match [`Self::Request`] on the same message
    /// to get the ID for a reply.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::InvalidMessage`] if the method is known but its params do not match.
    pub fn parse<'a, T: Deserialize<'a>>(&'a self) -> Result<Option<T>, CodecError> {
        let (Self::Request { method, params, .. } | Self::Notification { method, params }) = self;

        parse(method, params.as_ref())
    }
}

fn parse<'a, T: Deserialize<'a>>(
    method: &'a str,
    params: Option<&'a RawJson>,
) -> Result<Option<T>, CodecError> {
    let params = params.map(RawJson::get);
    // Try serde's `null` for variants without content before filling optional fields from `{}`.
    let call = read(method, params).or_else(|error| match params {
        None => read(method, Some("null")).or_else(|_| read(method, Some("{}"))),
        Some(json) if is_empty_object(json) => read(method, Some("null")),
        Some(_) => Err(error),
    });

    call.map_err(|_| CodecError::InvalidMessage)
}

// Returns `None` for a method name that `T` does not have.
fn read<'a, T: Deserialize<'a>>(
    method: &'a str,
    params: Option<&'a str>,
) -> Result<Option<T>, serde_json::Error> {
    let mut unknown_method = false;
    let members = Members {
        method: Some(method),
        params,
        unknown_method: &mut unknown_method,
    };

    match T::deserialize(MapAccessDeserializer::new(members)) {
        Err(_) if unknown_method => Ok(None),
        call => call.map(Some),
    }
}

// Presents the method and params of a message as the members of an object, with the method first,
// so that an adjacently tagged enum reads the params straight from their text.
struct Members<'a, 'u> {
    method: Option<&'a str>,
    params: Option<&'a str>,
    // Set when reading the method name fails, which means that the type does not have it.
    unknown_method: &'u mut bool,
}

impl<'a> MapAccess<'a> for Members<'a, '_> {
    type Error = serde_json::Error;

    fn next_key_seed<K: DeserializeSeed<'a>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let key = if self.method.is_some() {
            "method"
        } else if self.params.is_some() {
            "params"
        } else {
            return Ok(None);
        };

        seed.deserialize(BorrowedStrDeserializer::new(key))
            .map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'a>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        if let Some(method) = self.method.take() {
            let name = seed.deserialize(BorrowedStrDeserializer::new(method));
            *self.unknown_method = name.is_err();

            return name;
        }

        // A visitor asks for a value only after its key.
        let params = self
            .params
            .take()
            .ok_or_else(|| de::Error::custom("no member left"))?;

        seed.deserialize(&mut serde_json::Deserializer::from_str(params))
    }
}

fn is_empty_object(json: &str) -> bool {
    json.strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .is_some_and(|inside| inside.trim_ascii().is_empty())
}
