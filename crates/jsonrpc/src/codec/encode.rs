use std::io::{self, Write};

use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeMap},
};

use super::error::CodecError;
use crate::{
    Id, Message, RawJson,
    nesting::{self, Text},
    protocol::{VERSION, valid_id_number, valid_params},
};

pub fn encode_within(message: &Message, limit: usize) -> Result<String, CodecError> {
    let mut output = Output {
        bytes: Vec::new(),
        limit,
    };
    // serde_json limits recursion only on input, so the writer counts the nesting.
    // The text in a message is a `RawJson`, which is checked when it is made.
    nesting::write(
        &mut output,
        &Outgoing(message),
        nesting::MAX_DEPTH,
        Text::Checked,
    )
    .map_err(|error| {
        if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
            CodecError::TooLarge
        } else {
            CodecError::InvalidMessage
        }
    })?;

    String::from_utf8(output.bytes).map_err(|_| CodecError::InvalidMessage)
}

struct Outgoing<'a>(&'a Message);

impl Serialize for Outgoing<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("jsonrpc", VERSION)?;

        match self.0 {
            Message::Request { id, .. }
            | Message::Success { id, .. }
            | Message::Failure { id, .. } => {
                if let Id::Number(number) = id
                    && !valid_id_number(number)
                {
                    return Err(S::Error::custom("invalid id"));
                }

                map.serialize_entry("id", id)?;
            },
            Message::Notification { .. } => {},
        }

        match self.0 {
            Message::Request { method, params, .. } | Message::Notification { method, params } => {
                if !valid_params(params) {
                    return Err(S::Error::custom("invalid params"));
                }

                map.serialize_entry("method", method)?;
                if let Some(params) = params {
                    map.serialize_entry("params", params)?;
                }
            },
            Message::Success { result, .. } => map.serialize_entry("result", result)?,
            Message::Failure { error, .. } => {
                // Unlike a `RawJson`, a `Value` can hold the object key that serde_json reserves,
                // which a peer refuses.
                if let Some(data) = &error.data {
                    RawJson::new(data).map_err(S::Error::custom)?;
                }

                map.serialize_entry("error", error)?;
            },
        }

        map.end()
    }
}

struct Output {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }

        self.bytes.extend_from_slice(bytes);

        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
