use kelson_jsonrpc::{
    CodecError, Id, Message, MessageLimit, RawJson, decode, encode, serde_json::Number,
};

#[test]
fn invalid_json_is_distinct_from_an_invalid_message() {
    for bytes in [
        b"".as_slice(),
        b"{",
        br#"{"method":1,}"#,
        br#"{"jsonrpc":"2.0","method":"ok"}{}"#,
        b"{\"jsonrpc\":\"2.0\",\"method\":\"ok\",\"extra\":\"\xff\"}",
    ] {
        assert_eq!(decode(bytes), Err(CodecError::InvalidJson), "{bytes:?}");
    }
}

#[test]
fn ignored_fields_do_not_change_the_classification_of_an_invalid_id() {
    let nested = format!("{}0{}", "[".repeat(130), "]".repeat(130));
    for extra in ["0", "1e500", &nested] {
        let request =
            |id: &str| format!(r#"{{"jsonrpc":"2.0","method":"ping","id":{id},"extra":{extra}}}"#);
        decode(request("1").as_bytes()).unwrap();
        assert_eq!(
            decode(request("true").as_bytes()),
            Err(CodecError::InvalidMessage),
            "{extra}"
        );
    }
}

fn assert_invalid_message_in_both_orders(params: &str) {
    for input in [
        format!(r#"{{"jsonrpc":"2.0","method":"ping","id":true,"params":{params}}}"#),
        format!(r#"{{"jsonrpc":"2.0","method":"ping","params":{params},"id":true}}"#),
    ] {
        assert_eq!(
            decode(input.as_bytes()),
            Err(CodecError::InvalidMessage),
            "{input}"
        );
    }
}

#[test]
fn invalid_id_and_large_exponent_are_classified_independently_of_field_order() {
    assert_invalid_message_in_both_orders("[1e500]");
}

#[test]
fn invalid_id_and_deep_nesting_are_classified_independently_of_field_order() {
    let nested = format!("{}0{}", "[".repeat(130), "]".repeat(130));
    assert_invalid_message_in_both_orders(&nested);
}

#[test]
fn an_invalid_id_does_not_hide_later_syntax_errors() {
    for input in [
        r#"{"jsonrpc":"2.0","method":"ping","id":true,"params":[1e+]}"#,
        r#"{"jsonrpc":"2.0","method":"ping","id":true,"params":["\q"]}"#,
        r#"{"jsonrpc":"2.0","method":"ping","id":true,"extra":[5,]}"#,
        r#"{"jsonrpc":"2.0","method":"ping","id":true}{}"#,
    ] {
        assert_eq!(
            decode(input.as_bytes()),
            Err(CodecError::InvalidJson),
            "{input}"
        );
    }
}

#[test]
fn malformed_and_ambiguous_objects_are_rejected() {
    for input in [
        r#"null"#,
        r#"[]"#,
        r#"[{"jsonrpc":"2.0","id":1,"method":"go"}]"#,
        r#"["2.0",1,"go"]"#,
        r#"{"method":"go"}"#,
        r#"{"jsonrpc":"1.0","method":"go"}"#,
        r#"{"jsonrpc":"2.0","method":null}"#,
        r#"{"jsonrpc":"2.0","method":"go","id":false}"#,
        r#"{"jsonrpc":"2.0","method":"go","id":1.25}"#,
        r#"{"jsonrpc":"2.0","method":"go","id":-0}"#,
        r#"{"jsonrpc":"2.0","method":"go","id":18446744073709551616}"#,
        r#"{"jsonrpc":"2.0","method":"go","id":null,"id":1}"#,
        r#"{"jsonrpc":"2.0","method":"go","params":null}"#,
        r#"{"jsonrpc":"2.0","method":"go","params":7}"#,
        r#"{"jsonrpc":"2.0","method":"go","id":1,"result":null}"#,
        r#"{"jsonrpc":"2.0","id":1,"params":[],"result":0}"#,
        r#"{"jsonrpc":"2.0","method":"go","result":1}"#,
        r#"{"jsonrpc":"2.0","method":"go","error":{"code":5,"message":"bad"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"go","error":{"code":5,"message":"bad"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"params":[],"error":{"code":5,"message":"bad"}}"#,
        r#"{"jsonrpc":"2.0","id":1}"#,
        r#"{"jsonrpc":"2.0","result":null}"#,
        r#"{"jsonrpc":"2.0","id":1,"result":null,"error":{"code":5,"message":"bad"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"error":null}"#,
        r#"{"jsonrpc":"2.0","id":1,"error":[5,"bad"]}"#,
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":5}}"#,
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":1.5,"message":"bad"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":5,"code":6,"message":"bad"}}"#,
    ] {
        assert_eq!(
            decode(input.as_bytes()),
            Err(CodecError::InvalidMessage),
            "{input}"
        );
    }
}

// A limit also reads a message without the member, when asked to, and checks everything else.
#[test]
fn a_missing_jsonrpc_is_accepted_only_when_asked() {
    for line in [
        r#"{"id":1,"method":"ping"}"#,
        r#"{"method":"ready","params":[1]}"#,
        r#"{"id":1,"result":true}"#,
        r#"{"id":1,"error":{"code":-32601,"message":"no"}}"#,
    ] {
        let bytes = line.as_bytes();
        let with_member = line.replacen('{', r#"{"jsonrpc":"2.0","#, 1);
        let limit = MessageLimit::new(bytes.len()).unwrap();
        assert_eq!(
            limit.decode(bytes),
            Err(CodecError::InvalidMessage),
            "{line}"
        );
        assert_eq!(
            limit.decode_lenient(bytes),
            Ok(decode(with_member.as_bytes()).unwrap()),
            "{line}"
        );

        let below = MessageLimit::new(bytes.len() - 1).unwrap();
        assert_eq!(below.decode_lenient(bytes), Err(CodecError::TooLarge));
    }

    for line in [
        // The member is there with another value.
        r#"{"jsonrpc":"1.0","method":"ready"}"#,
        r#"{"jsonrpc":null,"method":"ready"}"#,
        r#"{"jsonrpc":2.0,"method":"ready"}"#,
        // Repeated members, IDs, params and shapes are checked as before.
        r#"{"jsonrpc":"2.0","jsonrpc":"2.0","method":"ready"}"#,
        r#"{"method":"ready","method":"ready"}"#,
        r#"{"id":1.5,"method":"ping"}"#,
        r#"{"method":"ready","params":1}"#,
        r#"{"result":true}"#,
        r#"["ready"]"#,
    ] {
        assert_eq!(
            MessageLimit::default().decode_lenient(line.as_bytes()),
            Err(CodecError::InvalidMessage),
            "{line}"
        );
    }
}

#[test]
fn invalid_outgoing_fields_are_rejected() {
    let invalid = Message::Notification {
        method: "go".into(),
        params: Some(RawJson::default()),
    };
    let fractional = Message::Success {
        id: Id::Number(Number::from_f64(1.5).unwrap()),
        result: RawJson::default(),
    };
    let negative_zero = Message::Success {
        id: Id::Number("-0".parse().unwrap()),
        result: RawJson::default(),
    };

    for message in [invalid, fractional, negative_zero] {
        assert_eq!(encode(&message), Err(CodecError::InvalidMessage));
    }
}
