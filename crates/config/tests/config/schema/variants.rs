use std::net::IpAddr;

use kelson_config::{
    schemars::{self, JsonSchema},
    serde::Deserialize,
};
use serde_json::json;

use super::fixtures::{Port, accepts, assert_refused, assert_taken, load};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Limit {
    Off,
    Fixed(#[expect(dead_code, reason = "only the decoding matters")] u16),
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Listen {
    Tcp {
        #[serde(rename = "port")]
        _port: u16,
    },
    Unix {
        #[serde(rename = "path")]
        _path: String,
    },
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
enum Retry {
    Times(#[expect(dead_code, reason = "only the decoding matters")] u16),
    Never,
}

#[test]
fn a_choice_of_a_number_and_a_restricted_string_takes_a_held_reference() {
    #[derive(Deserialize, JsonSchema)]
    #[serde(untagged)]
    enum NumberOrLetter {
        Number(#[expect(dead_code, reason = "only the decoding matters")] u16),
        Letter(#[expect(dead_code, reason = "only the decoding matters")] char),
    }

    assert_taken::<NumberOrLetter>(&[json!(1), json!("a"), json!("${UNSET:-}a")]);
    assert_refused::<NumberOrLetter>(&[json!("ab")]);

    // The order of the variants does not change which reference the choice takes.
    #[derive(Deserialize, JsonSchema)]
    #[serde(untagged)]
    enum LetterOrNumber {
        Letter(#[expect(dead_code, reason = "only the decoding matters")] char),
        Number(#[expect(dead_code, reason = "only the decoding matters")] u16),
    }

    assert_taken::<LetterOrNumber>(&[json!(1), json!("a"), json!("${UNSET:-}a")]);

    // A branch that refers to a definition does not take every string.
    #[derive(Deserialize, JsonSchema)]
    #[serde(untagged)]
    enum PortOrLetter {
        Port(#[expect(dead_code, reason = "only the decoding matters")] Port),
        Letter(#[expect(dead_code, reason = "only the decoding matters")] char),
    }

    assert_taken::<PortOrLetter>(&[json!("a"), json!("${UNSET:-}a")]);
    assert_refused::<PortOrLetter>(&[json!("ab")]);
}

#[test]
fn enum_variants_take_references() {
    assert_taken::<Limit>(&[json!("off"), json!("${OFF}"), json!({ "fixed": "${PORT}" })]);
    assert_refused::<Limit>(&[json!("abc"), json!({ "fixed": "1" })]);
    assert_taken::<Option<Limit>>(&[json!(null), json!("${OFF}")]);
    assert_taken::<Retry>(&[
        json!({ "kind": "times", "value": "${PORT}" }),
        json!({ "kind": "never" }),
    ]);
    assert_refused::<Retry>(&[json!({ "kind": "times", "value": "1" })]);
    assert_taken::<Listen>(&[
        json!({ "kind": "tcp", "port": 1 }),
        json!({ "kind": "unix", "path": "${PORT}" }),
    ]);
}

// Two flattened enums put each `oneOf` under an `allOf`.
#[test]
fn flattened_tagged_enums_take_references() {
    #[derive(Deserialize, JsonSchema)]
    #[serde(tag = "from")]
    enum Source {
        Letter {
            #[serde(rename = "letter")]
            _letter: char,
        },
        Address {
            #[serde(rename = "address")]
            _address: IpAddr,
        },
    }

    #[derive(Deserialize, JsonSchema)]
    #[serde(tag = "to")]
    enum Sink {
        Mark {
            #[serde(rename = "mark")]
            _mark: char,
        },
        Nowhere,
    }

    #[derive(Deserialize, JsonSchema)]
    struct Route {
        #[serde(flatten)]
        _source: Source,
        #[serde(flatten)]
        _sink: Sink,
    }

    assert_taken::<Route>(&[
        json!({ "from": "Letter", "letter": "${UNSET:-a}", "to": "Mark", "mark": "${UNSET:-b}" }),
        json!({ "from": "Address", "address": "${UNSET:-127.0.0.1}", "to": "Nowhere" }),
    ]);
}

// `extend` can also give a field a `const`. Such a field is a tag only when several variants each
// fix it to a different value.
#[test]
fn a_const_field_of_a_tagged_enum_takes_a_reference() {
    #[derive(Deserialize, JsonSchema)]
    #[serde(tag = "kind", rename_all = "lowercase")]
    enum Protocol {
        Http {
            #[serde(rename = "version")]
            #[schemars(extend("const" = "v1"))]
            _version: String,
        },
        Grpc {
            #[serde(rename = "version")]
            #[schemars(extend("const" = "v1"))]
            _version: String,
        },
    }

    #[derive(Deserialize, JsonSchema)]
    #[serde(tag = "kind", content = "value", rename_all = "lowercase")]
    enum Release {
        Pinned(
            #[expect(dead_code, reason = "only the decoding matters")]
            #[schemars(extend("const" = "v1"))]
            String,
        ),
        Latest,
    }

    // A single variant leaves nothing to select.
    #[derive(Deserialize, JsonSchema)]
    #[serde(tag = "kind", rename_all = "lowercase")]
    enum Only {
        Http {
            #[serde(rename = "version")]
            #[schemars(extend("const" = "v1"))]
            _version: String,
        },
    }

    assert_taken::<Protocol>(&[json!({ "kind": "grpc", "version": "${UNSET:-v1}" })]);
    assert!(!accepts::<Protocol>(
        &json!({ "kind": "grpc", "version": "v2" })
    ));
    assert_taken::<Release>(&[json!({ "kind": "pinned", "value": "${UNSET:-v1}" })]);
    assert_taken::<Only>(&[json!({ "kind": "${UNSET:-http}", "version": "${UNSET:-v1}" })]);
}

// Widening a tag would let one reference match every variant of the `oneOf`.
#[test]
fn the_tag_of_a_tagged_enum_stays_a_fixed_name() {
    let internal = json!({ "kind": "${KIND}", "port": 1 });
    assert!(!accepts::<Listen>(&internal));
    assert!(load::<Listen>(&internal).is_ok());

    let adjacent = json!({ "kind": "${UNSET:-never}" });
    assert!(!accepts::<Retry>(&adjacent));
    assert!(load::<Retry>(&adjacent).is_ok());
}

// The schema cannot tell that serde buffers some inputs, or what a reference gives, so it accepts
// these settings that the load rejects.
#[test]
fn the_schema_accepts_some_references_that_the_load_rejects() {
    #[derive(Deserialize, JsonSchema)]
    struct Inner {
        #[serde(rename = "port")]
        _port: u16,
    }

    #[derive(Deserialize, JsonSchema)]
    struct Flat {
        #[serde(flatten)]
        _inner: Inner,
    }

    #[derive(Deserialize, JsonSchema)]
    #[serde(untagged)]
    enum Untagged {
        Port(#[expect(dead_code, reason = "only the failure matters")] u16),
    }

    let flat = json!({ "port": "${PORT}" });
    assert!(accepts::<Flat>(&flat));
    assert_eq!(load::<Flat>(&flat).unwrap_err().reason, "wrong type");

    let untagged = json!("${PORT}");
    assert!(accepts::<Untagged>(&untagged));
    assert_eq!(
        load::<Untagged>(&untagged).unwrap_err().reason,
        "invalid value"
    );

    let internal = json!({ "kind": "tcp", "port": "${PORT}" });
    assert!(accepts::<Listen>(&internal));
    assert_eq!(load::<Listen>(&internal).unwrap_err().reason, "wrong type");

    // `serde_json::Number` reads with `deserialize_any`, so the reference stays a string.
    let any = json!("${PORT}");
    assert!(accepts::<serde_json::Number>(&any));
    assert_eq!(
        load::<serde_json::Number>(&any).unwrap_err().reason,
        "wrong type"
    );

    // The pattern of a number looks only at the two ends of the string.
    let two = json!("${PORT}${PORT}");
    assert!(accepts::<u16>(&two));
    assert_eq!(load::<u16>(&two).unwrap_err().reason, "wrong type");
}
