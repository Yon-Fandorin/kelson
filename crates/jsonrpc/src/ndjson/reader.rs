//! Reads newline-delimited JSON-RPC messages and skips the rest of an oversized line.

use std::{fmt, panic::AssertUnwindSafe};

use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    task,
};

use super::{FrameError, inspect::LineInspector};
use crate::{CodecError, Message, MessageLimit, codec};

/// Reader of one JSON-RPC message per line from a Tokio byte stream.
///
/// Keep this reader for the lifetime of the stream. It can buffer bytes from
/// later messages. Cancelling [`Self::recv`] preserves the current position.
pub struct NdjsonReader<R> {
    input: BufReader<R>,
    line: Vec<u8>,
    discarding: bool,
    limit: MessageLimit,
    allow_missing_jsonrpc: bool,
    inspect: Option<LineInspector>,
}

impl<R: AsyncRead + Unpin> NdjsonReader<R> {
    /// Starts at a message boundary with the default [`MessageLimit`].
    pub fn new(input: R) -> Self {
        Self {
            input: BufReader::new(input),
            line: Vec::new(),
            discarding: false,
            limit: MessageLimit::default(),
            allow_missing_jsonrpc: false,
            inspect: None,
        }
    }

    /// Sets the largest message this reader accepts. Set it before the first
    /// read.
    #[must_use]
    pub fn max_message_size(mut self, limit: MessageLimit) -> Self {
        self.limit = limit;

        self
    }

    /// Accepts a message without the `jsonrpc` member as well. It is off by default.
    ///
    /// JSON-RPC 2.0 requires the member, so turn this on only for a peer that leaves it out. A
    /// member other than `"2.0"`, `null` included, is still refused, and every other check
    /// stays. [`NdjsonWriter`](crate::NdjsonWriter) always writes the member.
    #[must_use]
    pub fn allow_missing_jsonrpc(mut self) -> Self {
        self.allow_missing_jsonrpc = true;

        self
    }

    /// Calls `inspect` before decoding each complete line, even an empty or malformed one.
    /// The bytes exclude LF and retain any CR. Lines over the limit and an unterminated
    /// final fragment are skipped.
    ///
    /// Redact secrets before logging. The callback runs inside [`Self::recv`], so hand
    /// slow work off to another task. If it panics, the panic propagates out of `recv`.
    #[must_use]
    pub fn inspect_lines(mut self, inspect: impl FnMut(&[u8]) + Send + Sync + 'static) -> Self {
        self.inspect = Some(AssertUnwindSafe(Box::new(inspect)));

        self
    }

    /// Reads through LF or CRLF. Returns `None` at a clean end of stream.
    ///
    /// # Errors
    ///
    /// Empty lines, malformed messages and stray carriage returns fail one
    /// line. A line over the [`MessageLimit`], excluding its delimiter,
    /// fails as soon as the excess is known. The next call skips any remainder
    /// through LF before reading another message. EOF during that skip ends
    /// the stream. Other unterminated lines return [`FrameError::Truncated`].
    /// An I/O error leaves any partial line buffered.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the [line callback](Self::inspect_lines). Discard the reader
    /// if you catch it.
    pub async fn recv(&mut self) -> Result<Option<Message>, FrameError> {
        loop {
            let buffer = self.input.fill_buf().await?;
            if buffer.is_empty() {
                return self.end_of_stream();
            }

            let newline = buffer.iter().position(|&byte| byte == b'\n');
            let part = &buffer[..newline.unwrap_or(buffer.len())];
            let consumed = part.len() + usize::from(newline.is_some());

            if self.discarding {
                self.input.consume(consumed);
                self.discarding = newline.is_none();
                if self.discarding {
                    // A stream of immediately available bytes may never reach LF.
                    task::yield_now().await;
                }

                continue;
            }

            // A trailing CR might be the first byte of a split delimiter.
            let last = part.last().or_else(|| self.line.last());
            let allowance = self.limit.get() + usize::from(last == Some(&b'\r'));
            if self.line.len() + part.len() > allowance {
                self.input.consume(consumed);
                self.line.clear();
                self.discarding = newline.is_none();

                return Err(CodecError::TooLarge.into());
            }

            self.line.extend_from_slice(part);
            self.input.consume(consumed);
            if newline.is_some() {
                if let Some(inspect) = &mut self.inspect {
                    inspect(&self.line);
                }

                let message = decode_line(&self.line, self.limit, self.allow_missing_jsonrpc);
                self.line.clear();

                return message.map(Some);
            }
        }
    }

    fn end_of_stream(&mut self) -> Result<Option<Message>, FrameError> {
        self.discarding = false;
        if !self.line.is_empty() {
            self.line.clear();

            return Err(FrameError::Truncated);
        }

        Ok(None)
    }
}

impl<R> fmt::Debug for NdjsonReader<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NdjsonReader")
            .field("buffered_bytes", &self.line.len())
            .field("discarding", &self.discarding)
            .field("limit", &self.limit.get())
            .finish_non_exhaustive()
    }
}

fn decode_line(
    line: &[u8],
    limit: MessageLimit,
    allow_missing_jsonrpc: bool,
) -> Result<Message, FrameError> {
    let json = line.strip_suffix(b"\r").unwrap_or(line);
    if json.contains(&b'\r') {
        return Err(FrameError::BareCarriageReturn);
    }

    Ok(codec::decode_within(
        json,
        limit.get(),
        allow_missing_jsonrpc,
    )?)
}
