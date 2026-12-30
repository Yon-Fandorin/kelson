//! Requests and notifications read and written as the application's own types.

#![cfg(test)]

use kelson_jsonrpc::{
    CodecError, Id, Incoming, Message, RawJson, decode, encode,
    serde_json::{self, Value, json},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
enum Event<'a> {
    Closed { session: u32 },
    Named { name: &'a str },
    Forward(RawJson),
    List { cursor: Option<u32> },
    Reset,
    Empty(()),
    Maybe(Option<u32>),
}

// A notification of `method` with `params` as written, if any.
fn notification(method: &str, params: Option<&str>) -> Message {
    let params = params.map_or(String::new(), |params| format!(r#","params":{params}"#));
    let text = format!(r#"{{"jsonrpc":"2.0","method":"{method}"{params}}}"#);

    decode(text.as_bytes()).unwrap()
}

#[test]
fn a_method_name_picks_the_variant_and_params_fill_it() {
    let closed = notification("closed", Some(r#"{"session":1}"#));
    assert_eq!(closed.parse(), Ok(Some(Event::Closed { session: 1 })));

    let request = decode(br#"{"jsonrpc":"2.0","id":7,"method":"closed","params":{"session":2}}"#);
    let request = request.unwrap();
    assert_eq!(request.parse(), Ok(Some(Event::Closed { session: 2 })));
    assert!(matches!(&request, Message::Request { id, .. } if *id == Id::Number(7.into())));

    // Params can borrow from the message and keep a part as text.
    let named = notification("named", Some(r#"{"name":"a"}"#));
    assert_eq!(named.parse(), Ok(Some(Event::Named { name: "a" })));
    let forward = notification("forward", Some(r#"{"b": [1]}"#));
    let Ok(Some(Event::Forward(body))) = forward.parse() else {
        panic!("expected a forwarded body");
    };

    assert_eq!(body.get(), r#"{"b": [1]}"#);
}

#[test]
fn incoming_calls_borrow_params_and_distinguish_unknown_methods_from_bad_params() {
    let request = Incoming::Request {
        id: Id::Null,
        method: "named".into(),
        params: Some(RawJson::new(&json!({"name": "a"})).unwrap()),
    };
    assert_eq!(request.parse(), Ok(Some(Event::Named { name: "a" })));

    let note = |method: &str| Incoming::Notification {
        method: method.into(),
        params: Some(RawJson::new(&json!({})).unwrap()),
    };
    assert_eq!(note("reset").parse(), Ok(Some(Event::Reset)));
    assert_eq!(note("unknown").parse::<Event<'_>>(), Ok(None));
    assert_eq!(
        note("named").parse::<Event<'_>>(),
        Err(CodecError::InvalidMessage)
    );
}

#[test]
fn an_unknown_method_name_is_none_whatever_its_params() {
    for params in [None, Some("{}"), Some("[1]"), Some(r#"{"session":1}"#)] {
        for method in ["opened", "Closed", ""] {
            let message = notification(method, params);
            assert_eq!(message.parse::<Event<'_>>(), Ok(None), "{message:?}");
        }
    }
}

#[test]
fn a_known_method_name_with_other_params_is_an_error() {
    for (method, params) in [
        ("closed", None),
        ("closed", Some("{}")),
        ("closed", Some(r#"{"session":"1"}"#)),
        ("closed", Some(r#"{"session":1,"session":2}"#)),
        ("reset", Some(r#"{"a":1}"#)),
        ("reset", Some("[]")),
        ("empty", Some("[1]")),
        ("maybe", Some(r#"["a"]"#)),
    ] {
        let message = notification(method, params);
        assert_eq!(
            message.parse::<Event<'_>>(),
            Err(CodecError::InvalidMessage),
            "{method} {params:?}"
        );
    }
}

#[test]
fn a_variant_without_required_fields_accepts_no_params_and_an_empty_object() {
    for params in [None, Some("{}"), Some("{ }"), Some("{\n}")] {
        for (method, expected) in [
            ("list", Event::List { cursor: None }),
            ("reset", Event::Reset),
            ("empty", Event::Empty(())),
            ("maybe", Event::Maybe(None)),
        ] {
            let message = notification(method, params);
            assert_eq!(message.parse(), Ok(Some(expected)), "{message:?}");
        }
    }
}

#[test]
fn a_response_has_no_method_name() {
    for text in [
        r#"{"jsonrpc":"2.0","id":1,"result":{"method":"reset"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"reset"}}"#,
    ] {
        let message = decode(text.as_bytes()).unwrap();
        assert_eq!(message.parse::<Event<'_>>(), Ok(None), "{text}");
    }
}

#[test]
fn a_value_becomes_a_notification_or_a_request() {
    for (event, expected) in [
        (
            Event::Closed { session: 1 },
            json!({"jsonrpc":"2.0","method":"closed","params":{"session":1}}),
        ),
        (Event::Reset, json!({"jsonrpc":"2.0","method":"reset"})),
        (Event::Empty(()), json!({"jsonrpc":"2.0","method":"empty"})),
        (
            Event::Maybe(None),
            json!({"jsonrpc":"2.0","method":"maybe"}),
        ),
    ] {
        let message = Message::notification(&event).unwrap();
        let bytes = encode(&message).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&bytes).unwrap(), expected);
        assert_eq!(message.parse(), Ok(Some(event)));
    }

    let request = Message::request(Id::String("7".into()), &Event::Named { name: "a" }).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&encode(&request).unwrap()).unwrap(),
        json!({"jsonrpc":"2.0","id":"7","method":"named","params":{"name":"a"}})
    );
}

#[test]
fn a_value_that_is_no_call_is_refused() {
    let deepest = |depth| (0..depth).fold(Value::Null, |value, _| Value::Array(vec![value]));
    for call in [
        json!(null),
        json!("reset"),
        json!(["reset", {}]),
        json!({}),
        json!({"params":{}}),
        json!({"method":1}),
        json!({"method":"a","params":1}),
        json!({"method":"a","params":"b"}),
        json!({"method":"a","extra":1}),
        json!({"method":"a","params":deepest(127)}),
    ] {
        assert_eq!(
            Message::notification(&call),
            Err(CodecError::InvalidMessage),
            "{call}"
        );
        assert_eq!(
            Message::request(Id::Null, &call),
            Err(CodecError::InvalidMessage),
            "{call}"
        );
    }

    // The deepest params that a message holds.
    let call = json!({"method":"a","params":deepest(126)});
    let message = Message::notification(&call).unwrap();
    assert_eq!(
        decode(encode(&message).unwrap().as_bytes()).unwrap(),
        message
    );
}
