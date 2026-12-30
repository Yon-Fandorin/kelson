//! Builds requests and notifications from one value that holds the method name and the params,
//! such as an adjacently tagged enum.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::valid_params;
use crate::{
    CodecError, Id, Message, RawJson,
    nesting::{self, Text},
    raw_json,
};

impl Message {
    /// Builds a notification from `call`, which serializes to an object with a `method` string
    /// and optionally `params`, such as an enum with
    /// `#[serde(tag = "method", content = "params")]`. Params that serialize to `null` are left
    /// out.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::InvalidMessage`] if `call` does not serialize to such an object, has
    /// another member, has params other than an object or array, nests too deep for a message, or
    /// holds a `RawValue` that [`RawJson::new`] refuses.
    pub fn notification<T: Serialize + ?Sized>(call: &T) -> Result<Self, CodecError> {
        let (method, params) = split(call)?;

        Ok(Self::Notification { method, params })
    }

    /// Builds a request with `id` from `call`, like [`Self::notification`].
    ///
    /// # Errors
    ///
    /// See [`Self::notification`].
    pub fn request<T: Serialize + ?Sized>(id: Id, call: &T) -> Result<Self, CodecError> {
        let (method, params) = split(call)?;

        Ok(Self::Request { id, method, params })
    }
}

// Serializes a call written as one value and returns its method and params.
fn split<T: Serialize + ?Sized>(call: &T) -> Result<(String, Option<RawJson>), CodecError> {
    let mut bytes = Vec::new();
    // The object of the call stands where the envelope of the message will.
    nesting::write(&mut bytes, call, nesting::MAX_DEPTH, Text::Unchecked)
        .map_err(|_| CodecError::InvalidMessage)?;
    // serde also reads a struct from an array, which is not a call.
    if !bytes.starts_with(b"{") {
        return Err(CodecError::InvalidMessage);
    }

    let call: Call = serde_json::from_slice(&bytes).map_err(|_| CodecError::InvalidMessage)?;
    let params = call.params.map(raw_json::from_checked);
    if !valid_params(&params) {
        return Err(CodecError::InvalidMessage);
    }

    Ok((call.method, params))
}

// The members that a call written as one value serializes to.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    method: String,
    // `null` reads as `None`.
    params: Option<Box<RawValue>>,
}
