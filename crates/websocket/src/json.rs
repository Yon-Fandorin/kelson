//! Encodes one bounded JSON value or decodes one complete text message.

use std::io::{self, Write};

use serde::{Serialize, de::DeserializeOwned};

use crate::WebSocketError;

pub fn encode<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<String, WebSocketError> {
    let mut output = Output {
        bytes: Vec::new(),
        limit,
        exceeded: false,
    };
    let result = serde_json::to_writer(&mut output, value);
    if output.exceeded {
        return Err(WebSocketError::SendTooLarge);
    }
    result.map_err(|_| WebSocketError::Encode)?;

    String::from_utf8(output.bytes).map_err(|_| WebSocketError::Encode)
}

struct Output {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            self.exceeded = true;
            return Err(io::ErrorKind::WriteZero.into());
        }

        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn decode<T: DeserializeOwned>(text: Option<String>) -> Result<Option<T>, WebSocketError> {
    text.map(|text| {
        serde_json::from_str(&text).map_err(|error| WebSocketError::Decode {
            line: error.line(),
            column: error.column(),
        })
    })
    .transpose()
}
