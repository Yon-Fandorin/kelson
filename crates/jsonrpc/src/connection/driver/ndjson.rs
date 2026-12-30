use std::{
    future::poll_fn,
    io,
    pin::{Pin, pin},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    task::yield_now,
};

use super::{Driver, state::next_outbound};
use crate::{
    CodecError, ConnectionError, FrameError, Line, NdjsonReader, NdjsonWriter,
    connection::inspect::LineInspector, ndjson::write_encoded,
};

// Input that reports EOF without polling `input` once `cut_off` is set, so that
// a line reader can finish its buffered lines without waiting for more.
struct CutoffInput<'a, R> {
    input: R,
    cut_off: &'a AtomicBool,
}

impl Driver {
    pub async fn ndjson<R, W>(
        mut self,
        reader: R,
        writer: W,
        allow_missing_jsonrpc: bool,
        inspect: LineInspector,
    ) where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        // Only this task uses the flag, so relaxed ordering is enough.
        let cut_off = AtomicBool::new(false);
        let input = CutoffInput {
            input: reader,
            cut_off: &cut_off,
        };
        let mut reader = NdjsonReader::new(input).max_message_size(self.inbound.limit);
        if allow_missing_jsonrpc {
            reader = reader.allow_missing_jsonrpc();
        }

        let mut writer = NdjsonWriter::new(writer).max_message_size(self.inbound.limit);
        if let Some(inspect) = inspect.0 {
            let receive = inspect.clone();
            reader = reader.inspect_lines(move |bytes| receive(Line::Received(bytes)));
            writer = writer.inspect_lines(move |bytes| inspect(Line::Sent(bytes)));
        }

        let read = async {
            loop {
                let message = reader
                    .recv()
                    .await
                    .map_err(|error| match error {
                        FrameError::Codec(CodecError::TooLarge) => ConnectionError::MessageTooLarge,
                        error => ConnectionError::Frame(Arc::new(error)),
                    })?
                    .ok_or(ConnectionError::Closed)?;

                // After a write failure, stop at the first item that needs room. A later
                // reply could otherwise end a stream successfully with an item missing.
                let mut receive = pin!(self.inbound.receive(message));
                poll_fn(|cx| match receive.as_mut().poll(cx) {
                    Poll::Pending if cut_off.load(Ordering::Relaxed) => {
                        Poll::Ready(Err(ConnectionError::Closed))
                    },
                    result => result,
                })
                .await?;

                // Let a waiting consumer drain a burst already in the read buffer.
                yield_now().await;
            }
        };

        let write = async {
            while let Some(outbound) =
                next_outbound(&mut self.outgoing, &mut self.answers, &mut self.unread).await
            {
                let (message, completion) = outbound.start(&self.inbound.shared, 0);
                self.completion = completion;

                write_encoded(&mut writer, message)
                    .await
                    .map_err(|error| ConnectionError::Frame(Arc::new(error)))?;
                self.completion.complete();
            }

            Err(ConnectionError::Closed)
        };

        let result = Self::run(&self.inbound.shared, async {
            let mut read = pin!(read);

            tokio::select! {
                biased;
                result = &mut read => result,
                result = write => {
                    if matches!(result, Err(ConnectionError::Frame(_))) {
                        // Buffered lines can still answer sent requests. The write error ends the
                        // connection unless routing a reply has already closed it.
                        cut_off.store(true, Ordering::Relaxed);
                        let _ = read.await;
                    }

                    result
                }
            }
        })
        .await;

        if let Err(error) = result {
            self.inbound.shared.close(error);
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for CutoffInput<'_, R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.cut_off.load(Ordering::Relaxed) {
            return Poll::Ready(Ok(()));
        }

        Pin::new(&mut self.input).poll_read(cx, buf)
    }
}
