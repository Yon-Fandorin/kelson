use kelson_error::{Error, Kind, RenderContext, Renderer, ResponseField, Violations};
use kelson_jsonrpc::{
    CodecError, Id, JsonRpcError, Message, RawJson, decode, encode, serde_json,
    serde_json::{Value, json},
};

use super::support::{arrays, huge_numbers};

#[test]
fn encoded_results_fit_the_decoder_recursion_limit() {
    let reply = |result| Message::Success {
        id: Id::Null,
        result,
    };

    let deepest = reply(arrays(126));
    assert_eq!(
        decode(encode(&deepest).unwrap().as_bytes()).unwrap(),
        deepest
    );

    // The limit applies to every element, not only the first.
    let nested = arrays(126).get().to_owned();
    for result in [
        arrays(127).get().to_owned(),
        format!("[0,{nested}]"),
        format!(r#"{{"a":0,"b":{nested}}}"#),
    ] {
        let deeper = reply(serde_json::from_str(&result).unwrap());
        assert_eq!(encode(&deeper), Err(CodecError::InvalidMessage), "{result}");
    }
}

#[test]
fn parameters_share_the_nesting_limit_of_a_result() {
    let messages = |depth| {
        [
            Message::Request {
                id: Id::Null,
                method: "go".into(),
                params: Some(arrays(depth)),
            },
            Message::Notification {
                method: "go".into(),
                params: Some(arrays(depth)),
            },
        ]
    };

    for message in messages(126) {
        assert_eq!(
            decode(encode(&message).unwrap().as_bytes()).unwrap(),
            message
        );
    }

    for message in messages(127) {
        assert_eq!(
            encode(&message),
            Err(CodecError::InvalidMessage),
            "{message:?}"
        );
    }
}

#[test]
fn objects_and_arrays_side_by_side_do_not_add_to_the_nesting() {
    let items = vec![json!({"tags": []}); 200];
    let message = Message::Notification {
        method: "go".into(),
        params: Some(RawJson::new(&items).unwrap()),
    };

    assert_eq!(
        decode(encode(&message).unwrap().as_bytes()).unwrap(),
        message
    );
}

#[test]
fn error_data_has_one_less_level_than_a_result() {
    let failure = |data| Message::Failure {
        id: Id::Null,
        error: JsonRpcError {
            code: 5,
            message: "missing".into(),
            data: Some(data),
        },
    };

    let json_object = |value| Value::Object([("cause".into(), value)].into_iter().collect());
    let nested = (0..125).fold(Value::Null, |value, _| json_object(value));

    let reply = failure(nested.clone());
    assert_eq!(decode(encode(&reply).unwrap().as_bytes()).unwrap(), reply);

    let deeper = failure(json_object(nested));
    assert_eq!(encode(&deeper), Err(CodecError::InvalidMessage));
}

#[test]
fn error_data_with_the_reserved_key_is_not_sent() {
    for value in [json!(5), json!("x"), json!("[1]")] {
        let data = json!({"$serde_json::private::RawValue": value, "note": 1});
        let reply = Message::Failure {
            id: Id::Null,
            error: JsonRpcError {
                code: 5,
                message: "missing".into(),
                data: Some(data),
            },
        };

        assert_eq!(encode(&reply), Err(CodecError::InvalidMessage));
    }
}

// Error arguments keep their JSON shape, so they add to the nesting of a reply.
#[test]
fn errors_with_deeply_nested_arguments_still_encode() {
    let tree = (0..200).fold(Value::Null, |value, _| Value::Array(vec![value]));
    let mut violations = Violations::new();
    let item = Error::new(Kind::InvalidArgument, "tree.node").arg("tree", &tree);
    violations.push_error("/tree", item);
    let error = Error::new(Kind::InvalidArgument, "tree.invalid")
        .arg("tree", &tree)
        .with_violations(violations);

    let renderer = Renderer::new().include([ResponseField::Args]);
    let message = Message::Failure {
        id: Id::Number(1.into()),
        error: JsonRpcError::render(&renderer, &error, &RenderContext::new()),
    };
    let bytes = encode(&message).unwrap();
    decode(bytes.as_bytes()).unwrap();
}

#[test]
fn content_that_the_parser_cannot_read_is_refused_as_it_arrives() {
    let nested = format!("{}{}", "[".repeat(127), "]".repeat(127));
    // `serde_json` cannot keep this key of its own as text.
    let reserved = r#"{"a":{"$serde_json::private::RawValue":"1"}}"#;
    for content in [r#"["\ud800"]"#, r#"{"\ud800":1}"#, &nested, reserved]
        .into_iter()
        .chain(huge_numbers())
    {
        for input in [
            format!(r#"{{"jsonrpc":"2.0","method":"go","params":{content}}}"#),
            format!(r#"{{"jsonrpc":"2.0","id":1,"result":{content}}}"#),
        ] {
            assert_eq!(
                decode(input.as_bytes()),
                Err(CodecError::InvalidMessage),
                "{input}"
            );
        }
    }

    let control = b"{\"jsonrpc\":\"2.0\",\"method\":\"go\",\"params\":[\"a\nb\"]}";
    assert_eq!(decode(control), Err(CodecError::InvalidJson));
}

#[test]
fn brackets_in_strings_do_not_count_toward_the_nesting_of_content() {
    let deepest = format!(r#"{}"\"[{{\\",["{{"]{}"#, "[".repeat(125), "]".repeat(125));
    let input = format!(r#"{{"jsonrpc":"2.0","id":1,"result":{deepest}}}"#);
    let message = decode(input.as_bytes()).unwrap();

    let Message::Success { result, .. } = &message else {
        panic!("expected a response");
    };

    assert_eq!(result.get(), deepest);
    assert_eq!(encode(&message).unwrap(), input);
}

// A line break inside a message would end a line of NDJSON.
#[test]
fn content_is_kept_as_it_arrived_and_sent_on_one_line() {
    let input =
        "{\"jsonrpc\":\"2.0\",\"method\":\"go\",\"params\":{\r\n  \"a\\nb\": [1,\n 2.50]\r\n}}";
    let message = decode(input.as_bytes()).unwrap();

    let Message::Notification {
        params: Some(params),
        ..
    } = &message
    else {
        panic!("expected a notification");
    };

    assert_eq!(params.get(), "{\r\n  \"a\\nb\": [1,\n 2.50]\r\n}");
    let bytes = encode(&message).unwrap();
    assert_eq!(
        bytes,
        r#"{"jsonrpc":"2.0","method":"go","params":{  "a\nb": [1, 2.50]}}"#
    );
}
