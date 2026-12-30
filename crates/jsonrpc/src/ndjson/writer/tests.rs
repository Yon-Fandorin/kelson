use tokio::io::duplex;

use super::*;
use crate::encode;

fn notification() -> Message {
    Message::Notification {
        method: "ready".into(),
        params: None,
    }
}

#[tokio::test]
async fn a_prepared_message_is_checked_against_the_writer_limit() {
    let limit = MessageLimit::new(encode(&notification()).unwrap().len()).unwrap();
    let longer = Message::Notification {
        method: "ready!".into(),
        params: None,
    };
    let mut output = Vec::new();
    let mut writer = NdjsonWriter::new(&mut output).max_message_size(limit);

    // A value prepared under a larger limit fits when its size equals the writer limit.
    write_encoded(&mut writer, encode(&notification()).unwrap())
        .await
        .unwrap();

    // One byte more writes nothing and leaves the writer usable.
    assert!(matches!(
        write_encoded(&mut writer, encode(&longer).unwrap()).await,
        Err(FrameError::Codec(CodecError::TooLarge))
    ));
    write_encoded(&mut writer, encode(&notification()).unwrap())
        .await
        .unwrap();
    assert_eq!(
        output,
        format!("{}\n", encode(&notification()).unwrap())
            .repeat(2)
            .as_bytes()
    );
}

#[tokio::test]
async fn a_closed_writer_reports_closure_before_validation() {
    let limit = MessageLimit::new(encode(&notification()).unwrap().len()).unwrap();
    let (sender, receiver) = duplex(1);
    let mut writer = NdjsonWriter::new(sender).max_message_size(limit);
    drop(receiver);
    assert!(matches!(
        writer.send(&notification()).await,
        Err(FrameError::Io(_))
    ));

    let invalid = Message::Notification {
        method: "bad".into(),
        params: Some(crate::RawJson::default()),
    };
    let longer = Message::Notification {
        method: "ready!".into(),
        params: None,
    };
    let prepared = encode(&longer).unwrap();
    assert!(matches!(
        writer.send(&invalid).await,
        Err(FrameError::WriterClosed)
    ));
    assert!(matches!(
        write_encoded(&mut writer, prepared).await,
        Err(FrameError::WriterClosed)
    ));
}
