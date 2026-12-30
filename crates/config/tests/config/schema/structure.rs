use std::collections::BTreeMap;

use kelson_config::{
    Config,
    schemars::{self, JsonSchema, generate::SchemaSettings},
    serde::Deserialize,
};
use serde_json::{Value, json};

use super::fixtures::{Document, Port, accepts, assert_refused, assert_taken};

#[test]
fn a_field_that_takes_every_string_is_unchanged() {
    #[derive(Deserialize, JsonSchema)]
    #[serde(untagged)]
    enum Either {
        Number(#[expect(dead_code, reason = "only the schema matters")] u16),
        Text(#[expect(dead_code, reason = "only the schema matters")] String),
    }

    let value = |schema: Value| schema["definitions"]["Section"]["properties"]["value"].clone();

    let text = value(Config::new().schema::<Document<String>>().to_value());
    assert_eq!(text, json!({ "type": "string" }));

    let optional = value(
        Config::new()
            .schema::<Document<Option<String>>>()
            .to_value(),
    );
    assert_eq!(optional, json!({ "type": ["string", "null"] }));

    let either = Config::new().schema::<Either>().to_value();
    let number = &either["anyOf"][0];
    assert_eq!(number["type"], "integer");
    assert!(number.get("pattern").is_none());
    assert_eq!(either["anyOf"].as_array().unwrap().len(), 2);
}

#[test]
fn container_elements_take_references_but_containers_do_not() {
    assert_taken::<Vec<u16>>(&[json!(["${PORT}", 1])]);
    assert_refused::<Vec<u16>>(&[json!(["1"]), json!("${PORT}")]);
    assert_taken::<(u16, bool)>(&[json!(["${PORT}", "${FLAG}"])]);
    assert_taken::<BTreeMap<String, u16>>(&[json!({ "a": "${PORT}" })]);
    assert_refused::<BTreeMap<String, u16>>(&[json!({ "a": "1" }), json!("${PORT}")]);
    assert_taken::<Vec<Option<BTreeMap<String, Vec<Port>>>>>(&[json!([{ "a": ["${PORT}"] }])]);
    // A load cannot read integer keys, so only the schema of such a map is checked.
    assert!(accepts::<BTreeMap<u16, bool>>(&json!({ "1": "${FLAG}" })));
}

#[test]
fn descriptions_defaults_and_ranges_stay_beside_the_widened_value() {
    #[derive(JsonSchema)]
    struct Server {
        /// Port to listen on.
        #[serde(default = "port", rename = "port")]
        #[schemars(range(min = 1))]
        _port: u16,
        /// How fast to work.
        #[serde(default = "mode", rename = "mode")]
        #[schemars(extend("enum" = ["fast", "slow"]))]
        _mode: String,
    }

    fn port() -> u16 {
        8080
    }

    fn mode() -> String {
        "fast".to_owned()
    }

    let schema = Config::new().schema::<Server>().to_value();

    let port = &schema["properties"]["port"];
    assert_eq!(port["description"], "Port to listen on.");
    assert_eq!(port["default"], 8080);
    assert_eq!(port["minimum"], 1);
    assert_eq!(port["type"], json!(["integer", "string"]));

    let mode = &schema["properties"]["mode"];
    assert_eq!(mode["description"], "How fast to work.");
    assert_eq!(mode["default"], "fast");
    assert_eq!(mode["anyOf"][0]["enum"], json!(["fast", "slow"]));
    assert_eq!(mode["anyOf"][1]["type"], "string");
}

#[test]
fn a_builder_without_references_leaves_the_schema_as_it_is() {
    let config = Config::new().without_references();
    let schema = config.schema::<Document<u16>>().to_value();
    let plain = SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<Document<u16>>()
        .to_value();
    assert_eq!(schema, plain);
}
