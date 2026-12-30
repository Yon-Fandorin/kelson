use std::{
    net::IpAddr,
    num::{NonZeroI32, NonZeroU16},
};

use kelson_config::{
    schemars::{self, JsonSchema},
    serde::Deserialize,
};
use serde_json::json;

use super::fixtures::{Port, accepts, assert_refused, assert_taken};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Fast,
    Slow,
}

// Documented variants make `schemars` write one `oneOf` branch for each name.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Level {
    /// Writes little.
    Quiet,
    /// Writes much.
    Loud,
}

#[test]
fn a_number_or_boolean_takes_one_whole_reference() {
    assert_taken::<u16>(&[
        json!(5432),
        json!("${PORT}"),
        json!("${UNSET:-5432}"),
        json!("${UNSET:-${PORT}}"),
        json!("${PORT:?set\nPORT}"),
    ]);
    assert_refused::<u16>(&[
        json!("8080"),
        json!("abc"),
        json!(""),
        json!("80${PORT}"),
        json!("${PORT}0"),
        json!("$${PORT}"),
        json!("$$${PORT}"),
        json!(true),
        json!(null),
    ]);
    assert_taken::<i64>(&[json!("${NEGATIVE}")]);
    assert_taken::<f64>(&[json!(0.5), json!("${RATIO}")]);
    assert_refused::<f64>(&[json!("0.5")]);
    assert_taken::<bool>(&[json!(false), json!("${FLAG}")]);
    assert_refused::<bool>(&[json!("true"), json!(1)]);
}

#[test]
fn ranges_still_apply_to_numbers() {
    assert_refused::<u16>(&[json!(-1), json!(65536), json!(1.5)]);
    assert_refused::<NonZeroU16>(&[json!(0)]);
    assert_refused::<NonZeroI32>(&[json!(0)]);
    assert_taken::<NonZeroI32>(&[json!("${PORT}")]);
}

#[test]
fn a_restricted_string_takes_a_string_that_holds_a_reference() {
    assert_taken::<Mode>(&[
        json!("fast"),
        json!("${MODE}"),
        json!("fa${END}"),
        json!("${UNSET:-}slow"),
    ]);
    assert_refused::<Mode>(&[json!("abc"), json!("$${MODE}"), json!(1)]);
    assert_taken::<Level>(&[json!("quiet"), json!("${UNSET:-loud}")]);
    assert_refused::<Level>(&[json!("abc"), json!("$${UNSET:-loud}")]);
    assert_taken::<char>(&[json!("a"), json!("${UNSET:-a}")]);
    assert_refused::<char>(&[json!("ab")]);
    assert_taken::<IpAddr>(&[json!("${UNSET:-127.0.0.1}")]);

    // A load does not check a format, a pattern or a length, so only the schema is compared.
    #[derive(JsonSchema)]
    struct Restricted {
        #[serde(rename = "email")]
        _email: Option<Email>,
        #[serde(rename = "code")]
        _code: Option<Code>,
        #[serde(rename = "version")]
        _version: Option<Version>,
        #[serde(rename = "key")]
        _key: Option<Key>,
        // A `const` outside a `oneOf` selects nothing, so it takes a reference.
        #[serde(rename = "api")]
        #[schemars(extend("const" = "v2"))]
        _api: Option<String>,
    }

    #[derive(JsonSchema)]
    struct Email(
        #[expect(dead_code, reason = "only the schema matters")]
        #[schemars(email)]
        String,
    );

    #[derive(JsonSchema)]
    struct Code(
        #[expect(dead_code, reason = "only the schema matters")]
        #[schemars(length(min = 2, max = 3), regex(pattern = "^[0-9]+$"))]
        String,
    );

    #[derive(JsonSchema)]
    struct Version(
        #[expect(dead_code, reason = "only the schema matters")]
        #[schemars(extend("const" = "v1"))]
        String,
    );

    #[derive(JsonSchema)]
    struct Key(
        #[expect(dead_code, reason = "only the schema matters")]
        #[schemars(length(min = 20))]
        String,
    );

    for value in [
        json!({ "email": "admin@example.com", "code": "42", "version": "v1" }),
        json!({ "email": "${ADMIN}", "code": "${CODE}", "version": "${VERSION}" }),
        json!({ "email": "admin@${DOMAIN}", "code": "4${REST}", "version": "v${MAJOR}" }),
        // An odd run of `$` ends in a reference.
        json!({ "email": "$$${ADMIN}", "code": "$$${CODE}" }),
        json!({ "api": "${API}" }),
        // A reference may be shorter than the minimum length.
        json!({ "key": "${KEY}" }),
    ] {
        assert!(accepts::<Restricted>(&value), "the schema rejects {value}");
    }

    for value in [
        json!({ "email": "abc" }),
        json!({ "code": "ab" }),
        json!({ "code": "4" }),
        json!({ "code": "4444" }),
        json!({ "version": "v2" }),
        json!({ "version": "$${VERSION}" }),
        json!({ "version": "v$$$${MAJOR}" }),
        json!({ "version": "${VERSION" }),
        json!({ "api": "v1" }),
        json!({ "key": "short" }),
    ] {
        assert!(!accepts::<Restricted>(&value), "the schema accepts {value}");
    }
}

#[test]
fn a_fixed_set_of_numbers_takes_one_whole_reference() {
    #[derive(Deserialize, JsonSchema)]
    struct Workers(
        #[expect(dead_code, reason = "only the decoding matters")]
        #[schemars(extend("enum" = [1, 2]))]
        u8,
    );

    assert_taken::<Workers>(&[json!(1), json!("${UNSET:-2}")]);
    assert!(!accepts::<Workers>(&json!(3)));
    assert!(!accepts::<Workers>(&json!("1")));
    assert!(!accepts::<Workers>(&json!("1${PORT}")));

    #[derive(Deserialize, JsonSchema)]
    struct Replicas(
        #[expect(dead_code, reason = "only the decoding matters")]
        #[schemars(extend("const" = 3))]
        u8,
    );

    assert_taken::<Replicas>(&[json!(3), json!("${UNSET:-3}")]);
    assert!(!accepts::<Replicas>(&json!(1)));
    assert!(!accepts::<Replicas>(&json!("3")));
}

#[test]
fn options_and_scalar_definitions_take_references() {
    assert_taken::<Option<u16>>(&[json!(null), json!(1), json!("${PORT}")]);
    assert_refused::<Option<u16>>(&[json!("8080")]);
    assert_taken::<Option<Mode>>(&[json!(null), json!("slow"), json!("${MODE}")]);
    assert_refused::<Option<Mode>>(&[json!("abc")]);
    assert_taken::<Port>(&[json!("${PORT}")]);
    assert_refused::<Port>(&[json!("8080")]);
}
