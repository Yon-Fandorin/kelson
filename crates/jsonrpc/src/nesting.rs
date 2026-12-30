//! The nesting limit of one message and the writer that applies it, keeps a message on one line
//! and checks the JSON text put into it.

use std::io::{self, Write};

use serde::Serialize;
use serde_json::ser::Formatter;

use crate::parsed::Parsed;

// Largest number of nested objects and arrays in one message, including its envelope. It is the
// limit that `serde_json` applies to what it parses.
pub const MAX_DEPTH: usize = 127;

// Whether the JSON text that a value holds, as in a `RawValue` field, was read as `Parsed`.
#[derive(Clone, Copy, PartialEq)]
pub enum Text {
    Checked,
    Unchecked,
}

// Serializes `value` as compact JSON on one line with at most `limit` nested objects and
// arrays. Fails for `Unchecked` text that a peer would refuse.
pub fn write<T: Serialize + ?Sized>(
    output: impl Write,
    value: &T,
    limit: usize,
    text: Text,
) -> serde_json::Result<()> {
    let formatter = Bounded { left: limit, text };

    value.serialize(&mut serde_json::Serializer::with_formatter(
        output, formatter,
    ))
}

// Writes JSON on one line and fails once it nests deeper than its limit, so that serializing a
// deeply nested value stops long before the stack runs out.
struct Bounded {
    left: usize,
    text: Text,
}

impl Bounded {
    fn enter(&mut self) -> io::Result<()> {
        self.left = self.left.checked_sub(1).ok_or(io::ErrorKind::InvalidData)?;

        Ok(())
    }
}

impl Formatter for Bounded {
    fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.enter()?;

        writer.write_all(b"[")
    }

    fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.left += 1;

        writer.write_all(b"]")
    }

    fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.enter()?;

        writer.write_all(b"{")
    }

    fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.left += 1;

        writer.write_all(b"}")
    }

    fn write_raw_fragment<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        if !within(fragment, self.left) {
            return Err(io::ErrorKind::InvalidData.into());
        }

        if self.text == Text::Unchecked {
            serde_json::from_str::<Parsed>(fragment)?;
        }

        // Text kept from a peer can hold line breaks, which would end a line of NDJSON. In JSON
        // they can only be whitespace between tokens, so leaving them out keeps the value.
        for part in fragment.split(['\n', '\r']) {
            writer.write_all(part.as_bytes())?;
        }

        Ok(())
    }
}

// Returns whether `json`, which must be valid, has at most `limit` nested objects and arrays.
fn within(json: &str, limit: usize) -> bool {
    let mut depth = 0_usize;
    let mut bytes = json.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'"' => skip_string(&mut bytes),
            b'[' | b'{' => {
                depth += 1;
                if depth > limit {
                    return false;
                }
            },
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {},
        }
    }

    true
}

// Moves past the closing quote of a string, whose brackets do not nest anything.
fn skip_string(bytes: &mut impl Iterator<Item = u8>) {
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' => {
                bytes.next();
            },
            b'"' => return,
            _ => {},
        }
    }
}
