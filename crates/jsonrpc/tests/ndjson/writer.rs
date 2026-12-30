use std::{
    io,
    pin::{Pin, pin},
    sync::mpsc,
    task::{Context, Poll, Waker},
};

use kelson_jsonrpc::{
    CodecError, FrameError, MAX_MESSAGE_SIZE, Message, MessageLimit, NdjsonReader, NdjsonWriter,
    RawJson, encode,
};
use tokio::{
    io::{AsyncReadExt, AsyncWrite, BufWriter, duplex},
    time::timeout,
};

use super::support::{TIMEOUT, framed_message, notification};

#[tokio::test]
async fn inspect_lines_reports_each_write_attempt_after_validation() {
    let (record, lines) = mpsc::channel();
    let (sender, mut peer) = duplex(128);
    let expected = framed_message();
    let limit = MessageLimit::new(expected.len() - 1).unwrap();
    let mut writer = NdjsonWriter::new(sender)
        .max_message_size(limit)
        .inspect_lines(move |bytes| record.send(bytes.to_vec()).unwrap());
    let large = Message::Notification {
        method: "ready!".into(),
        params: None,
    };
    writer.send(&large).await.unwrap_err();
    assert!(lines.try_recv().is_err());

    writer.send(&notification()).await.unwrap();
    let mut wire = vec![0; expected.len()];
    peer.read_exact(&mut wire).await.unwrap();
    assert_eq!(wire, expected);
    assert_eq!(lines.try_recv().unwrap(), &wire[..wire.len() - 1]);

    drop(peer);
    assert!(matches!(
        writer.send(&notification()).await,
        Err(FrameError::Io(_))
    ));
    assert_eq!(lines.try_recv().unwrap(), &wire[..wire.len() - 1]);
    assert!(lines.try_recv().is_err());
}

#[tokio::test]
async fn validation_happens_before_writing_and_each_line_is_flushed() {
    let (sender, mut receiver) = duplex(128);
    let mut writer = NdjsonWriter::new(BufWriter::new(sender));
    let invalid = Message::Notification {
        method: "bad".into(),
        params: Some(RawJson::default()),
    };
    assert!(matches!(
        writer.send(&invalid).await,
        Err(FrameError::Codec(CodecError::InvalidMessage))
    ));

    writer.send(&notification()).await.unwrap();
    let expected = framed_message();
    let mut bytes = vec![0; expected.len()];
    timeout(TIMEOUT, receiver.read_exact(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bytes, expected);

    drop(writer);
    assert_eq!(receiver.read(&mut bytes).await.unwrap(), 0);
}

#[tokio::test]
async fn interrupted_write_cannot_be_followed_by_another_message() {
    let (record, lines) = mpsc::channel();
    let (sender, mut receiver) = duplex(1);
    let mut writer =
        NdjsonWriter::new(sender).inspect_lines(move |bytes| record.send(bytes.to_vec()).unwrap());
    let mut context = Context::from_waker(Waker::noop());
    let message = notification();
    assert!(pin!(writer.send(&message)).poll(&mut context).is_pending());
    // The callback sees the whole line before the first byte is written.
    assert!(
        lines
            .try_iter()
            .eq([encode(&message).unwrap().into_bytes()])
    );

    assert!(matches!(
        timeout(TIMEOUT, writer.send(&message)).await.unwrap(),
        Err(FrameError::WriterClosed)
    ));
    let mut received = Vec::new();
    timeout(TIMEOUT, receiver.read_to_end(&mut received))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(received, b"{");
}

#[tokio::test]
async fn broken_pipe_closes_the_writer() {
    let (sender, receiver) = duplex(1);
    let mut writer = NdjsonWriter::new(sender);
    drop(receiver);

    let failure = writer.send(&notification()).await;
    assert!(matches!(failure, Err(FrameError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe));
    assert!(matches!(
        writer.send(&notification()).await,
        Err(FrameError::WriterClosed)
    ));
}

// Accepts every write, then fails the flush with `failure` or never finishes it.
struct UnflushedWriter {
    failure: Option<io::ErrorKind>,
}

impl AsyncWrite for UnflushedWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.failure {
            Some(kind) => Poll::Ready(Err(kind.into())),
            None => Poll::Pending,
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn a_failed_or_cancelled_flush_closes_the_writer() {
    let message = notification();
    let mut writer = NdjsonWriter::new(UnflushedWriter {
        failure: Some(io::ErrorKind::Other),
    });
    let failure = writer.send(&message).await;
    assert!(matches!(failure, Err(FrameError::Io(e)) if e.kind() == io::ErrorKind::Other));
    assert!(matches!(
        writer.send(&message).await,
        Err(FrameError::WriterClosed)
    ));

    let mut writer = NdjsonWriter::new(UnflushedWriter { failure: None });
    let mut context = Context::from_waker(Waker::noop());
    assert!(pin!(writer.send(&message)).poll(&mut context).is_pending());
    assert!(matches!(
        timeout(TIMEOUT, writer.send(&message)).await.unwrap(),
        Err(FrameError::WriterClosed)
    ));
}

#[tokio::test]
async fn a_raised_limit_carries_a_message_over_the_default() {
    let limit = MessageLimit::new(MAX_MESSAGE_SIZE * 2).unwrap();
    let large = Message::Notification {
        method: "bulk".into(),
        params: Some(RawJson::new(&["a".repeat(MAX_MESSAGE_SIZE)]).unwrap()),
    };
    let mut bytes = Vec::new();
    NdjsonWriter::new(&mut bytes)
        .max_message_size(limit)
        .send(&large)
        .await
        .unwrap();

    let mut reader = NdjsonReader::new(bytes.as_slice()).max_message_size(limit);
    assert_eq!(reader.recv().await.unwrap().as_ref(), Some(&large));
    assert!(matches!(
        NdjsonReader::new(bytes.as_slice()).recv().await,
        Err(FrameError::Codec(CodecError::TooLarge))
    ));
    // A writer without the raised limit refuses the message and writes nothing.
    let mut refused = Vec::new();
    assert!(matches!(
        NdjsonWriter::new(&mut refused).send(&large).await,
        Err(FrameError::Codec(CodecError::TooLarge))
    ));
    assert!(refused.is_empty());
}
