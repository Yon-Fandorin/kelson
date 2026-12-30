use std::{
    io,
    pin::{Pin, pin},
    sync::mpsc,
    task::{Context, Poll, Waker},
};

use kelson_jsonrpc::{
    CodecError, FrameError, MAX_MESSAGE_SIZE, Message, MessageLimit, NdjsonReader, encode,
};
use tokio::{
    io::{AsyncRead, AsyncWriteExt, ReadBuf, duplex},
    time::timeout,
};

use super::support::{TIMEOUT, framed_message, notification};

struct ReadWithError {
    prefix: &'static [u8],
    error_pending: bool,
    suffix: &'static [u8],
}

impl AsyncRead for ReadWithError {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if !self.prefix.is_empty() {
            return Pin::new(&mut self.prefix).poll_read(cx, buf);
        }

        if self.error_pending {
            self.error_pending = false;
            return Poll::Ready(Err(io::ErrorKind::Other.into()));
        }

        Pin::new(&mut self.suffix).poll_read(cx, buf)
    }
}

#[tokio::test]
async fn inspect_lines_keeps_every_byte_before_lf_within_the_limit() {
    let (record, lines) = mpsc::channel();
    let input = b"\n\xff\r\na\rb\nlong\nend";
    let mut reader = NdjsonReader::new(input.as_slice())
        .max_message_size(MessageLimit::new(3).unwrap())
        .inspect_lines(move |bytes| record.send(bytes.to_vec()).unwrap());

    for _ in 0..5 {
        reader.recv().await.unwrap_err();
    }

    assert_eq!(reader.recv().await.unwrap(), None);
    assert!(lines.try_iter().eq([b"".as_slice(), b"\xff\r", b"a\rb"]));
}

#[tokio::test]
async fn malformed_lines_do_not_consume_the_next_message() {
    let mut input = b"\n{\r}\n\xff\n{}\n".to_vec();
    input.extend(framed_message());
    input.extend(b"{\"method\":\"ready\",\"jsonrpc\":\"2.0\"}\r\n");
    let mut reader = NdjsonReader::new(input.as_slice());

    assert!(matches!(
        reader.recv().await,
        Err(FrameError::Codec(CodecError::InvalidJson))
    ));
    assert!(matches!(
        reader.recv().await,
        Err(FrameError::BareCarriageReturn)
    ));
    assert!(matches!(
        reader.recv().await,
        Err(FrameError::Codec(CodecError::InvalidJson))
    ));
    assert!(matches!(
        reader.recv().await,
        Err(FrameError::Codec(CodecError::InvalidMessage))
    ));

    assert_eq!(reader.recv().await.unwrap(), Some(notification()));
    assert_eq!(reader.recv().await.unwrap(), Some(notification()));
    assert_eq!(reader.recv().await.unwrap(), None);
}

#[tokio::test]
async fn a_message_without_jsonrpc_is_read_only_when_allowed() {
    let input = b"{\"method\":\"ready\"}\r\n".as_slice();
    let mut strict = NdjsonReader::new(input);
    assert!(matches!(
        strict.recv().await,
        Err(FrameError::Codec(CodecError::InvalidMessage))
    ));

    let mut reader = NdjsonReader::new(input).allow_missing_jsonrpc();
    assert_eq!(reader.recv().await.unwrap(), Some(notification()));
    assert_eq!(reader.recv().await.unwrap(), None);
}

#[tokio::test]
async fn eof_requires_a_delimiter_even_after_a_complete_object() {
    for suffix in [b"".as_slice(), b"\r"] {
        let mut bytes = encode(&notification()).unwrap().into_bytes();
        bytes.extend(suffix);
        let mut reader = NdjsonReader::new(bytes.as_slice());

        assert!(matches!(reader.recv().await, Err(FrameError::Truncated)));
        assert_eq!(reader.recv().await.unwrap(), None);
    }
}

#[tokio::test]
async fn cancelled_reads_resume_inside_utf8_and_between_cr_and_lf() {
    let (record, lines) = mpsc::channel();
    let (mut sender, receiver) = duplex(128);
    let mut reader = NdjsonReader::new(receiver)
        .inspect_lines(move |bytes| record.send(bytes.to_vec()).unwrap());
    let mut context = Context::from_waker(Waker::noop());

    let fragments = [
        b"{\"jsonrpc\":\"2.0\",\"method\":\"\xc3".as_slice(),
        b"\xa9\"}\r",
    ];
    for fragment in fragments {
        sender.write_all(fragment).await.unwrap();
        assert!(pin!(reader.recv()).poll(&mut context).is_pending());
        assert!(lines.try_recv().is_err());
    }

    sender.write_all(b"\n").await.unwrap();
    drop(sender);
    let message = reader.recv().await.unwrap();
    assert_eq!(
        message,
        Some(Message::Notification {
            method: "é".into(),
            params: None
        })
    );
    assert_eq!(reader.recv().await.unwrap(), None);
    assert!(lines.try_iter().eq([fragments.concat()]));
}

#[tokio::test]
async fn io_error_preserves_a_partial_line() {
    let mut reader = NdjsonReader::new(ReadWithError {
        prefix: b"{\"jsonrpc\":\"2.0\",\"method\":\"rea",
        error_pending: true,
        suffix: b"dy\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"done\"}\n",
    });
    let next = Message::Notification {
        method: "done".into(),
        params: None,
    };

    timeout(TIMEOUT, async {
        let failure = reader.recv().await;
        assert!(matches!(failure, Err(FrameError::Io(e)) if e.kind() == io::ErrorKind::Other));
        assert_eq!(reader.recv().await.unwrap(), Some(notification()));
        assert_eq!(reader.recv().await.unwrap(), Some(next));
        assert_eq!(reader.recv().await.unwrap(), None);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn exact_limit_excludes_both_delimiters() {
    for delimiter in [b"\n".as_slice(), b"\r\n"] {
        let mut bytes = encode(&notification()).unwrap().into_bytes();
        bytes.resize(MAX_MESSAGE_SIZE, b' ');
        bytes.extend(delimiter);
        let mut reader = NdjsonReader::new(bytes.as_slice());

        assert_eq!(
            reader.recv().await.unwrap(),
            Some(notification()),
            "{delimiter:?}"
        );
        assert_eq!(reader.recv().await.unwrap(), None, "{delimiter:?}");
    }
}

#[tokio::test]
async fn exact_limit_allows_a_pending_cr_only_before_lf() {
    let mut prefix = encode(&notification()).unwrap().into_bytes();
    let limit = MessageLimit::new(prefix.len()).unwrap();
    prefix.push(b'\r');
    let next = Message::Notification {
        method: "done".into(),
        params: None,
    };
    let mut next_line = encode(&next).unwrap().into_bytes();
    next_line.push(b'\n');

    timeout(TIMEOUT, async {
        for suffix in [b"\n".as_slice(), b"x\n"] {
            let (mut sender, receiver) = duplex(128);
            let mut reader = NdjsonReader::new(receiver).max_message_size(limit);
            sender.write_all(&prefix).await.unwrap();
            let mut context = Context::from_waker(Waker::noop());
            assert!(pin!(reader.recv()).poll(&mut context).is_pending());

            sender.write_all(suffix).await.unwrap();
            sender.write_all(&next_line).await.unwrap();
            drop(sender);

            let result = reader.recv().await;
            if suffix == b"\n" {
                assert_eq!(result.unwrap(), Some(notification()));
            } else {
                assert!(matches!(
                    result,
                    Err(FrameError::Codec(CodecError::TooLarge))
                ));
            }

            assert_eq!(reader.recv().await.unwrap().as_ref(), Some(&next));
            assert_eq!(reader.recv().await.unwrap(), None);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn oversized_line_fails_before_lf_and_skips_one_remainder() {
    let (mut sender, receiver) = duplex(MAX_MESSAGE_SIZE + 1);
    let mut reader = NdjsonReader::new(receiver);
    let excess = vec![b'x'; MAX_MESSAGE_SIZE + 1];
    sender.write_all(&excess).await.unwrap();

    let failure = timeout(TIMEOUT, reader.recv()).await.unwrap();
    assert!(matches!(
        failure,
        Err(FrameError::Codec(CodecError::TooLarge))
    ));

    sender.write_all(b"discarded").await.unwrap();
    let mut context = Context::from_waker(Waker::noop());
    assert!(pin!(reader.recv()).poll(&mut context).is_pending());

    sender.write_all(&framed_message()).await.unwrap();
    sender.write_all(b"{}\n").await.unwrap();
    drop(sender);
    assert!(matches!(
        reader.recv().await,
        Err(FrameError::Codec(CodecError::InvalidMessage))
    ));
    assert_eq!(reader.recv().await.unwrap(), None);
}

#[tokio::test]
async fn oversized_complete_line_and_truncated_tail_each_fail_once() {
    let mut input = vec![b'x'; MAX_MESSAGE_SIZE + 1];
    input.push(b'\n');
    input.extend(framed_message());
    input.extend(vec![b'y'; MAX_MESSAGE_SIZE + 1]);
    let mut reader = NdjsonReader::new(input.as_slice());

    assert!(matches!(
        reader.recv().await,
        Err(FrameError::Codec(CodecError::TooLarge))
    ));
    assert_eq!(reader.recv().await.unwrap(), Some(notification()));
    assert!(matches!(
        reader.recv().await,
        Err(FrameError::Codec(CodecError::TooLarge))
    ));
    assert_eq!(reader.recv().await.unwrap(), None);
}
