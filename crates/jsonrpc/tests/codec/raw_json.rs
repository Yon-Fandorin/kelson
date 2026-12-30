use std::collections::BTreeMap;

use kelson_jsonrpc::{
    CodecError, Message, RawJson, encode, serde_json,
    serde_json::{Value, json, value::RawValue},
};
use serde::{Deserialize, Serialize};

use super::support::{huge_numbers, raw};

#[test]
fn json_built_once_goes_into_messages_and_own_types_as_it_is() {
    #[derive(Deserialize, Serialize)]
    struct Report {
        queue: RawJson,
    }

    let queue = RawJson::new(&["a", "b"]).unwrap();
    assert_eq!(queue.get(), r#"["a","b"]"#);
    let report = Report {
        queue: queue.clone(),
    };
    for params in [queue.clone(), RawJson::new(&report).unwrap()] {
        let message = Message::Notification {
            method: "queued".into(),
            params: Some(params.clone()),
        };
        let bytes = encode(&message).unwrap();
        assert!(bytes.contains(r#"["a","b"]"#));
    }

    let read: Report = RawJson::new(&report).unwrap().parse().unwrap();
    assert_eq!(read.queue, queue);
}

// A peer refuses such content, so a message that holds it would end its connection.
#[test]
fn raw_json_read_by_serde_is_checked_like_content_that_arrives() {
    #[derive(Deserialize)]
    struct Report {
        queue: RawJson,
    }

    let report: Report = serde_json::from_str(r#"{"queue":["a"]}"#).unwrap();
    assert_eq!(report.queue.get(), r#"["a"]"#);
    let nested = format!("{}{}", "[".repeat(128), "]".repeat(128));
    for content in [r#"["\ud800"]"#, r#"{"\ud800":1}"#, &nested]
        .into_iter()
        .chain(huge_numbers())
    {
        assert!(
            serde_json::from_str::<RawJson>(content).is_err(),
            "{content}"
        );
        let report = format!(r#"{{"queue":{content}}}"#);
        assert!(serde_json::from_str::<Report>(&report).is_err(), "{report}");
    }
}

#[test]
fn text_in_a_value_to_send_is_checked_like_content_that_arrives() {
    let text = |content: &str| RawValue::from_string(content.to_owned()).unwrap();
    let item = text(r#"["a"]"#);
    assert_eq!(RawJson::new(&[&item]).unwrap().get(), r#"[["a"]]"#);

    for content in [r#"["\ud800"]"#].into_iter().chain(huge_numbers()) {
        let item = text(content);
        let call = BTreeMap::from([("method", text(r#""a""#)), ("params", item.clone())]);

        assert_eq!(
            RawJson::new(&[item]),
            Err(CodecError::InvalidMessage),
            "{content}"
        );
        assert_eq!(
            Message::notification(&call),
            Err(CodecError::InvalidMessage),
            "{content}"
        );
    }
}

#[test]
fn raw_json_refuses_what_no_message_holds_and_hides_its_content() {
    let nested = |depth| (0..depth).fold(Value::Null, |value, _| Value::Array(vec![value]));
    assert_eq!(RawJson::new(&nested(126)).unwrap(), {
        let text = format!("{}null{}", "[".repeat(126), "]".repeat(126));

        serde_json::from_str(&text).unwrap()
    });

    assert_eq!(
        RawJson::new(&nested(127)).unwrap_err(),
        CodecError::InvalidMessage
    );
    // A map key has to be a string.
    let keyed = BTreeMap::from([((1, 2), 3)]);
    assert_eq!(
        RawJson::new(&keyed).unwrap_err(),
        CodecError::InvalidMessage
    );

    assert_eq!(RawJson::default().get(), "null");
    let secret = raw(json!("hunter2"));
    assert_eq!(format!("{secret:?}"), "RawJson { .. }");
    assert_eq!(secret.parse::<u64>(), Err(CodecError::InvalidMessage));
    assert_eq!(secret.parse::<&str>(), Ok("hunter2"));
    assert_ne!(secret, raw(json!("hunter3")));
}
