//! Writes and flushes one JSON-RPC message per line and closes after interrupted I/O.

use std::{fmt, panic::AssertUnwindSafe};

use tokio::io::{AsyncWrite, AsyncWriteExt};

use super::{FrameError, inspect::LineInspector};
use crate::{CodecError, Message, MessageLimit};

/// Writer of one JSON-RPC message per line to a Tokio byte stream.
pub struct NdjsonWriter<W> {
    output: Option<W>,
    limit: MessageLimit,
    inspect: Option<LineInspector>,
}

impl<W: AsyncWrite + Unpin> NdjsonWriter<W> {
    /// Starts at a message boundary with the default [`MessageLimit`].
    pub fn new(output: W) -> Self {
        Self {
            output: Some(output),
            limit: MessageLimit::default(),
            inspect: None,
        }
    }

    /// Sets the largest message this writer sends.
    #[must_use]
    pub fn max_message_size(mut self, limit: MessageLimit) -> Self {
        self.limit = limit;

        self
    }

    /// Calls `inspect` with the encoded bytes before appending LF and writing the line.
    /// A rejected message is skipped. A write or flush that fails or is cancelled has
    /// already passed the whole line to the callback.
    ///
    /// Redact secrets before logging. Hand slow work off to another task.
    /// If the callback panics,
    /// the writer drops its stream and the panic propagates to the caller.
    #[must_use]
    pub fn inspect_lines(mut self, inspect: impl FnMut(&[u8]) + Send + Sync + 'static) -> Self {
        self.inspect = Some(AssertUnwindSafe(Box::new(inspect)));

        self
    }

    /// Writes compact JSON followed by LF and flushes the stream.
    ///
    /// # Errors
    ///
    /// A codec error writes nothing. Correct the message and try again.
    /// If I/O fails or the future is cancelled during I/O, this writer drops
    /// its stream and further sends return [`FrameError::WriterClosed`].
    /// Discard the underlying connection even if the stream was borrowed.
    /// The peer may already have received some or all of the message.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the [line callback](Self::inspect_lines).
    pub async fn send(&mut self, message: &Message) -> Result<(), FrameError> {
        self.write_line(|limit| limit.encode(message)).await
    }

    // A closed writer reports WriterClosed before any codec error.
    async fn write_line(
        &mut self,
        encode: impl FnOnce(MessageLimit) -> Result<String, CodecError>,
    ) -> Result<(), FrameError> {
        let mut stream = self.output.take().ok_or(FrameError::WriterClosed)?;
        let mut bytes = match encode(self.limit) {
            Ok(text) => text.into_bytes(),
            Err(error) => {
                self.output = Some(stream);

                return Err(error.into());
            },
        };

        if let Some(inspect) = &mut self.inspect {
            inspect(&bytes);
        }

        bytes.push(b'\n');
        stream.write_all(&bytes).await?;
        stream.flush().await?;
        self.output = Some(stream);

        Ok(())
    }
}

impl<W> fmt::Debug for NdjsonWriter<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NdjsonWriter")
            .field("closed", &self.output.is_none())
            .field("limit", &self.limit.get())
            .finish_non_exhaustive()
    }
}

// The driver has already validated the message. The writer still enforces its own limit.
pub async fn write_encoded<W: AsyncWrite + Unpin>(
    writer: &mut NdjsonWriter<W>,
    message: String,
) -> Result<(), FrameError> {
    writer
        .write_line(|limit| {
            if message.len() > limit.get() {
                return Err(CodecError::TooLarge);
            }

            Ok(message)
        })
        .await
}

#[cfg(test)]
mod tests;
