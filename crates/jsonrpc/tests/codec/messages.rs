use std::fmt::Debug;

use kelson_error::{Error, Kind, RenderContext, Renderer};
use kelson_jsonrpc::{
    CodecError, Id, Incoming, JsonRpcError, Message, ProtocolError, RawJson, decode, encode,
    serde_json,
    serde_json::{Number, Value, json},
};

use super::support::raw;

#[track_caller]
fn round_trip(message: Message, expected: Value) {
    let bytes = encode(&message).unwrap();
    assert!(!bytes.contains('\n'));
    assert_eq!(serde_json::from_str::<Value>(&bytes).unwrap(), expected);
    assert_eq!(decode(bytes.as_bytes()).unwrap(), message);
}

#[test]
fn incoming_preserves_the_request_id_method_and_params() {
    let request =
        Message::request(Id::Number(7.into()), &json!({"method":"get","params":[1]})).unwrap();
    assert_eq!(
        Incoming::try_from(request),
        Ok(Incoming::Request {
            id: Id::Number(7.into()),
            method: "get".into(),
            params: Some(raw(json!([1]))),
        })
    );
}

#[test]
fn incoming_preserves_the_notification_method_and_params() {
    let note = decode(br#"{"jsonrpc":"2.0","method":"log","params":{"level":2}}"#).unwrap();
    assert_eq!(
        Incoming::try_from(note),
        Ok(Incoming::Notification {
            method: "log".into(),
            params: Some(raw(json!({"level":2}))),
        })
    );
}

#[test]
fn incoming_returns_both_kinds_of_response_unchanged() {
    for response in [
        Message::Success {
            id: Id::Number(7.into()),
            result: raw(json!([1])),
        },
        Message::Failure {
            id: Id::String("a".into()),
            error: ProtocolError::InvalidParams.into(),
        },
    ] {
        assert_eq!(Incoming::try_from(response.clone()), Err(response));
    }
}

#[test]
fn a_request_ignores_unknown_fields_and_keeps_its_id() {
    let request = br#"{
        "method":"approve","id":"7","params":{"_meta":{"trace":"abc"}},
        "jsonrpc":"2.0","extra":true
    }"#;
    let Message::Request { id, method, params } = decode(request).unwrap() else {
        panic!("expected a request");
    };

    assert_eq!(id, Id::String("7".into()));
    assert_eq!(method, "approve");
    assert_eq!(params, Some(raw(json!({"_meta":{"trace":"abc"}}))));

    round_trip(
        Message::Success {
            id,
            result: RawJson::default(),
        },
        json!({"jsonrpc":"2.0","id":"7","result":null}),
    );
}

#[test]
fn notifications_omit_the_id_even_with_positional_arguments() {
    round_trip(
        Message::Notification {
            method: "log".into(),
            params: Some(raw(json!(["a\nb", 1]))),
        },
        json!({"jsonrpc":"2.0","method":"log","params":["a\nb",1]}),
    );
    round_trip(
        Message::Notification {
            method: "ready".into(),
            params: None,
        },
        json!({"jsonrpc":"2.0","method":"ready"}),
    );
    round_trip(
        Message::Request {
            id: Id::Null,
            method: "check".into(),
            params: None,
        },
        json!({"jsonrpc":"2.0","id":null,"method":"check"}),
    );
}

#[test]
fn integer_ids_survive_both_directions_without_rounding() {
    for number in [Number::from(i64::MIN), 0.into(), 7.into(), u64::MAX.into()] {
        let id = Id::Number(number.clone());
        round_trip(
            Message::Request {
                id: id.clone(),
                method: "price".into(),
                params: Some(raw(json!({"sku":"A"}))),
            },
            json!({"jsonrpc":"2.0","id":number,"method":"price","params":{"sku":"A"}}),
        );
        round_trip(
            Message::Success {
                id,
                result: raw(json!(42)),
            },
            json!({"jsonrpc":"2.0","id":number,"result":42}),
        );
    }
}

#[test]
fn owned_and_borrowed_values_accept_the_same_ids() {
    for (value, id) in [
        (json!("7"), Id::String("7".into())),
        (Value::Null, Id::Null),
        (json!(i64::MIN), Id::Number(i64::MIN.into())),
        (json!(0), Id::Number(0.into())),
        (json!(u64::MAX), Id::Number(u64::MAX.into())),
    ] {
        assert_eq!(Id::try_from(&value).unwrap(), id);
        assert_eq!(Id::try_from(value).unwrap(), id);
    }

    for text in [
        "false",
        "[]",
        "{}",
        "-0",
        "1.0",
        "1e0",
        "-9223372036854775809",
        "18446744073709551616",
    ] {
        let value: Value = serde_json::from_str(text).unwrap();
        assert_eq!(
            Id::try_from(&value),
            Err(CodecError::InvalidMessage),
            "{text}"
        );
        assert_eq!(
            Id::try_from(value),
            Err(CodecError::InvalidMessage),
            "{text}"
        );
    }
}

#[test]
fn standard_errors_keep_their_negative_codes() {
    for (kind, code, message) in [
        (ProtocolError::ParseError, -32700, "Parse error"),
        (ProtocolError::InvalidRequest, -32600, "Invalid Request"),
        (ProtocolError::MethodNotFound, -32601, "Method not found"),
        (ProtocolError::InvalidParams, -32602, "Invalid params"),
        (ProtocolError::InternalError, -32603, "Internal error"),
    ] {
        round_trip(
            Message::Failure {
                id: Id::Null,
                error: kind.into(),
            },
            json!({"jsonrpc":"2.0","id":null,"error":{"code":code,"message":message}}),
        );
    }
}

#[test]
fn application_errors_use_the_rendered_public_body() {
    let error = Error::new(Kind::NotFound, "order.missing")
        .with_public_message("Order missing")
        .context("private context");
    let rendered = JsonRpcError::render(&Renderer::new(), &error, &RenderContext::new());
    round_trip(
        Message::Failure {
            id: Id::Number(1.into()),
            error: rendered,
        },
        json!({"jsonrpc":"2.0","id":1,"error":{
            "code":5,"message":"Order missing","data":{"code":"order.missing"}
        }}),
    );
}

#[test]
fn explicit_null_error_data_survives_a_round_trip() {
    let error = JsonRpcError {
        code: -32001,
        message: "busy".into(),
        data: Some(Value::Null),
    };
    round_trip(
        Message::Failure {
            id: Id::String("a".into()),
            error,
        },
        json!({"jsonrpc":"2.0","id":"a","error":{"code":-32001,"message":"busy","data":null}}),
    );
}

#[test]
fn debug_output_leaves_out_params_results_and_error_text() {
    // Stands for a password or a token, wherever a message can carry one.
    const SECRET: &str = "hunter2";
    let id = || Id::String("7".into());
    let messages: &[(&dyn Debug, &str)] = &[
        (
            &Message::Request {
                id: id(),
                method: "sign_in".into(),
                params: Some(raw(json!({ SECRET: SECRET }))),
            },
            r#"Request { id: String("7"), method: "sign_in", .. }"#,
        ),
        (
            &Message::Notification {
                method: "signed_in".into(),
                params: Some(raw(json!([SECRET]))),
            },
            r#"Notification { method: "signed_in", .. }"#,
        ),
        (
            &Incoming::Request {
                id: id(),
                method: "sign_in".into(),
                params: Some(raw(json!({ SECRET: SECRET }))),
            },
            r#"Request { id: String("7"), method: "sign_in", .. }"#,
        ),
        (
            &Incoming::Notification {
                method: "signed_in".into(),
                params: Some(raw(json!([SECRET]))),
            },
            r#"Notification { method: "signed_in", .. }"#,
        ),
        (
            &Message::Success {
                id: id(),
                result: raw(json!(SECRET)),
            },
            r#"Success { id: String("7"), .. }"#,
        ),
        (
            &Message::Failure {
                id: id(),
                error: JsonRpcError {
                    code: -32001,
                    message: SECRET.into(),
                    data: Some(json!({ SECRET: SECRET })),
                },
            },
            r#"Failure { id: String("7"), code: -32001, .. }"#,
        ),
    ];

    for &(message, expected) in messages {
        assert_eq!(format!("{message:?}"), expected);
        let pretty = format!("{message:#?}");
        assert!(!pretty.contains(SECRET), "{pretty}");
    }
}
