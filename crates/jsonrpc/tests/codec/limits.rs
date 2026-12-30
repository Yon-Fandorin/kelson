use kelson_jsonrpc::{
    CodecError, Id, MAX_MESSAGE_SIZE, Message, MessageLimit, RawJson, decode, encode,
    serde_json::{Number, Value, json},
};

use super::support::{arrays, raw};

#[test]
fn limit_counts_encoded_bytes_and_failures_do_not_affect_the_next_message() {
    let reply = |text: String| Message::Success {
        id: Id::Number(1.into()),
        result: raw(Value::String(text)),
    };
    let overhead = encode(&reply(String::new())).unwrap().len();
    let mut text = "é\n".to_owned();
    text.push_str(&"a".repeat(MAX_MESSAGE_SIZE - overhead - 4));

    let message = reply(text.clone());
    let mut bytes = encode(&message).unwrap();
    assert_eq!(bytes.len(), 4 * 1024 * 1024);
    assert_eq!(decode(bytes.as_bytes()).unwrap(), message);

    text.push('a');
    bytes.push(' ');
    assert_eq!(encode(&reply(text)), Err(CodecError::TooLarge));
    assert_eq!(decode(bytes.as_bytes()), Err(CodecError::TooLarge));

    let next = reply("ok".into());
    assert_eq!(decode(encode(&next).unwrap().as_bytes()).unwrap(), next);
}

#[test]
fn a_message_limit_rejects_zero_and_huge_values_and_defaults_to_4_mib() {
    // The largest limit that `MessageLimit::new` documents.
    let largest = isize::MAX as usize - 128 * 1024;
    assert!(MessageLimit::new(0).is_err());
    assert!(MessageLimit::new(usize::MAX).is_err());
    assert!(MessageLimit::new(largest + 1).is_err());
    assert_eq!(MessageLimit::new(largest).unwrap().get(), largest);
    assert_eq!(MessageLimit::new(1).unwrap().get(), 1);
    assert_eq!(MessageLimit::default().get(), MAX_MESSAGE_SIZE);
}

#[test]
fn a_configured_limit_applies_to_both_directions_and_can_exceed_the_default() {
    let reply = |text: String| Message::Success {
        id: Id::Number(1.into()),
        result: raw(Value::String(text)),
    };
    let overhead = encode(&reply(String::new())).unwrap().len();

    // A lower limit rejects one byte past it in both directions.
    let low = MessageLimit::new(overhead + 10).unwrap();
    let fits = reply("é".repeat(5));
    let bytes = low.encode(&fits).unwrap();
    assert_eq!(bytes.len(), low.get());
    assert_eq!(low.decode(bytes.as_bytes()).unwrap(), fits);
    let mut longer = bytes.clone();
    longer.push(' ');
    assert_eq!(low.decode(longer.as_bytes()), Err(CodecError::TooLarge));
    assert_eq!(
        low.encode(&reply("a".repeat(11))),
        Err(CodecError::TooLarge)
    );
    // The size check runs before the UTF-8 check.
    assert_eq!(low.decode(&[0xff; 64]), Err(CodecError::TooLarge));

    // A higher limit accepts a message the default rejects.
    let high = MessageLimit::new(MAX_MESSAGE_SIZE + 1024).unwrap();
    let large = reply("a".repeat(MAX_MESSAGE_SIZE));
    assert_eq!(encode(&large), Err(CodecError::TooLarge));
    let bytes = high.encode(&large).unwrap();
    assert_eq!(decode(bytes.as_bytes()), Err(CodecError::TooLarge));
    assert_eq!(high.decode(bytes.as_bytes()).unwrap(), large);
}

#[test]
fn encoding_checks_size_depth_params_and_id() {
    let reply = |result: RawJson| Message::Success {
        id: Id::Number(1.into()),
        result,
    };
    let fits = reply(raw(json!("secret")));
    let limit = MessageLimit::new(encode(&fits).unwrap().len()).unwrap();
    assert!(limit.encode(&fits).is_ok());

    for (limit, message, expected) in [
        (limit, reply(raw(json!("secret!"))), CodecError::TooLarge),
        // The default limit holds the deep value, so only its depth can refuse it.
        (
            MessageLimit::default(),
            reply(arrays(127)),
            CodecError::InvalidMessage,
        ),
        (
            limit,
            Message::Notification {
                method: "bad".into(),
                params: Some(raw(json!(false))),
            },
            CodecError::InvalidMessage,
        ),
        (
            limit,
            Message::Success {
                id: Id::Number(Number::from_f64(1.5).unwrap()),
                result: RawJson::default(),
            },
            CodecError::InvalidMessage,
        ),
    ] {
        assert_eq!(limit.encode(&message), Err(expected), "{message:?}");
    }
}
