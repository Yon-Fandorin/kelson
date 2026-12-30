//! Version negotiation and kelson message shapes.

use kelson_jsonrpc::{
    CodecError, Id, decode, encode, extension, serde_json,
    serde_json::{Value, json},
};

#[test]
fn only_an_explicit_compatible_capability_enables_extensions() {
    let mut params = extension::initialize();
    params["locale"] = json!("ko");
    assert!(extension::supports_kelson(&params));

    for invalid in [
        json!({}),
        json!({"version":1}),
        json!({"version":1,"capabilities":{}}),
        json!({"version":1,"capabilities":{"kelson":false}}),
        json!({"version":1,"capabilities":{"kelson":"true"}}),
        json!({"version":2,"capabilities":{"kelson":true}}),
    ] {
        assert!(!extension::supports_kelson(&invalid), "{invalid}");
    }
}

#[test]
fn method_names_are_the_wire_contract() {
    for (constant, name) in [
        (extension::INITIALIZE, "initialize"),
        (extension::PING, "kelson/ping"),
        (extension::SUBSCRIBE, "kelson/subscribe"),
        (extension::UNSUBSCRIBE, "kelson/unsubscribe"),
        (extension::EVENT, "kelson/event"),
        (extension::PROGRESS, "kelson/progress"),
        (extension::CANCEL, "kelson/cancel"),
        (extension::ACK, "kelson/ack"),
    ] {
        assert_eq!(constant, name);
    }
}

#[test]
fn cursor_and_progress_keep_their_json_types() {
    assert_eq!(
        extension::subscription(&["a"], None),
        json!({"topics":["a"]})
    );
    assert_eq!(
        extension::subscription(&["a", "b"], Some(0)),
        json!({"topics":["a","b"],"from_seq":0})
    );

    let note = extension::progress(&Id::String("7".into()), Value::Null).unwrap();
    let bytes = encode(&note).unwrap();
    assert_eq!(decode(bytes.as_bytes()).unwrap(), note);
    assert_eq!(
        serde_json::from_str::<Value>(&bytes).unwrap(),
        json!({"jsonrpc":"2.0","method":"kelson/progress","params":{"id":"7","item":null}})
    );
}

#[test]
fn progress_requires_a_number_that_can_also_identify_the_final_reply() {
    for text in ["1.5", "-0", "1e0", "18446744073709551616"] {
        let id = Id::Number(text.parse().unwrap());
        assert_eq!(
            extension::progress(&id, 0),
            Err(CodecError::InvalidMessage),
            "{text}"
        );
    }

    for id in [Id::Number(i64::MIN.into()), Id::Number(u64::MAX.into())] {
        let note = extension::progress(&id, 0).unwrap();
        assert_eq!(decode(encode(&note).unwrap().as_bytes()).unwrap(), note);
    }
}

#[test]
fn a_progress_item_shares_the_nesting_limit_of_its_message() {
    let nested = |depth| (0..depth).fold(Value::Null, |value, _| Value::Array(vec![value]));
    let note = extension::progress(&Id::Null, nested(125)).unwrap();
    assert_eq!(decode(encode(&note).unwrap().as_bytes()).unwrap(), note);
    assert_eq!(
        extension::progress(&Id::Null, nested(126)),
        Err(CodecError::InvalidMessage)
    );
}
