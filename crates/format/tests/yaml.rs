//! Tests the YAML rules shared by the direct functions and the format selector.

use std::collections::BTreeMap;

use kelson_format::{
    Format,
    serde::{Deserialize, de::IgnoredAny},
    yaml,
};

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Server {
    port: u16,
    enabled: bool,
}

#[test]
fn empty_input_and_comments_leave_no_values() {
    for text in ["", "# Just a comment.\n"] {
        assert_eq!(yaml::from_str::<Option<Server>>(text).unwrap(), None);
        assert_eq!(yaml::from_str::<Server>(text).unwrap(), Server::default());
        assert!(yaml::from_str::<Vec<u8>>(text).unwrap().is_empty());
        assert!(
            yaml::from_str::<BTreeMap<String, u8>>(text)
                .unwrap()
                .is_empty()
        );
    }

    for text in ["---\n---\n", "%YAML 1.2\n---\n"] {
        assert_eq!(yaml::from_str::<Option<Server>>(text).unwrap(), None);
    }
}

#[test]
fn plain_yes_and_leading_zero_integers_stay_text() {
    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(untagged)]
    enum Scalar {
        Boolean(bool),
        Number(u64),
        Text(String),
    }

    let values: Vec<Scalar> = yaml::from_str("[yes, 0755, true, 755]").unwrap();

    assert_eq!(
        values,
        [
            Scalar::Text("yes".into()),
            Scalar::Text("0755".into()),
            Scalar::Boolean(true),
            Scalar::Number(755),
        ]
    );
    assert!(yaml::from_str::<Server>("enabled: yes").is_err());
    assert!(yaml::from_str::<Server>("port: \"8080\"").is_err());
}

#[test]
fn number_and_boolean_errors_omit_the_invalid_text() {
    for field in ["port", "enabled"] {
        let input = format!("{field}: private-value");
        let error = yaml::from_str::<Server>(&input).unwrap_err();

        assert!(!error.to_string().contains("private-value"));
        assert!(!format!("{error:?}").contains("private-value"));
    }
}

#[test]
fn enum_variants_can_be_tags_or_keys() {
    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(rename_all = "lowercase")]
    enum Shape {
        Point,
        Circle(u32),
        Square { side: u32 },
    }

    for text in [
        "[point, circle: 2, square: {side: 3}]",
        "[!point , !circle 2, !square {side: 3}]",
    ] {
        assert_eq!(
            yaml::from_str::<Vec<Shape>>(text).unwrap(),
            [Shape::Point, Shape::Circle(2), Shape::Square { side: 3 }]
        );
    }

    assert!(yaml::from_str::<Shape>("!triangle point").is_err());
}

#[test]
fn typed_scalars_ignore_unknown_tags() {
    let server: Server = Format::Yaml
        .decode("port: !port 8080\nextra: !x {a: !y [1]}\n")
        .unwrap();

    assert_eq!(server.port, 8080);
    assert_eq!(yaml::from_str::<&str>("!vault x").unwrap(), "x");
}

#[test]
fn an_unknown_tag_becomes_a_map_in_a_flattened_field() {
    #[derive(Deserialize)]
    struct Settings {
        #[serde(flatten)]
        rest: BTreeMap<String, BTreeMap<String, u32>>,
    }

    let settings: Settings = yaml::from_str("extra: !x 3").unwrap();

    assert_eq!(settings.rest["extra"]["x"], 3);
}

#[test]
fn a_trailing_empty_document_is_allowed_but_a_second_value_is_not() {
    let text = String::from("first\n---\n");
    let value: &str = yaml::from_slice(text.as_bytes()).unwrap();

    assert_eq!(value, "first");
    assert_eq!(yaml::from_str::<String>("a\n ---\n").unwrap(), "a ---");
    for text in [
        "first\n---\nsecond\n",
        "first\n...\n ---\n",
        "first\n...\n...---\n",
    ] {
        assert!(Format::Yaml.decode::<String>(text).is_err());
    }
}

#[test]
fn one_anchor_can_supply_many_aliases() {
    let text = format!("- &name shop\n{}", "- *name\n".repeat(150));
    let names: Vec<&str> = yaml::from_str(&text).unwrap();

    assert_eq!(names, ["shop"; 151]);
}

#[test]
fn a_thousand_maps_can_merge_twenty_fields_each() {
    let mut text = String::from("- &base\n");
    for field in 0..20 {
        text.push_str(&format!("  key{field}: {field}\n"));
    }

    text.push_str(&"- <<: *base\n".repeat(1_000));
    let maps: Vec<BTreeMap<String, u8>> = Format::Yaml.decode(text).unwrap();

    assert_eq!(maps.len(), 1_001);
    assert_eq!(maps[0].len(), 20);
    assert!(maps.iter().all(|map| map == &maps[0]));
}

#[test]
fn a_list_can_exceed_a_million_events_even_with_an_anchor() {
    let text = format!("&all [{}0]", "0,".repeat(1_000_000));
    let numbers: Vec<u8> = yaml::from_str(&text).unwrap();

    assert_eq!(numbers.len(), 1_000_001);
}

#[test]
fn nested_aliases_cannot_replay_over_a_hundred_thousand_events() {
    type Row = Vec<u8>;
    type Block = Vec<Row>;

    let row = "0, ".repeat(10);
    let block = "*row, ".repeat(100);
    let blocks = "*block, ".repeat(100);
    let text = format!("- &row [{row}]\n- &block [{block}]\n- [{blocks}]\n");

    assert!(yaml::from_str::<(Row, Block, Vec<Block>)>(&text).is_err());
}

#[test]
fn aliases_cannot_add_twenty_mebibytes_of_text() {
    let text = format!("- &s {}\n- [{}]", "x".repeat(4096), "*s, ".repeat(5_120));

    assert!(yaml::from_str::<(String, Vec<String>)>(&text).is_err());
}

#[test]
fn text_without_aliases_can_exceed_sixteen_mebibytes() {
    let text = "x".repeat(17 * 1024 * 1024);

    assert_eq!(yaml::from_str::<&str>(&text).unwrap(), text);
}

#[test]
fn many_anchors_aliases_and_merges_can_be_read() {
    let names = "- &name shop\n- *name\n".repeat(50_001);
    let merges = format!("- &base {{}}\n{}", "- <<: *base\n".repeat(10_001));

    assert_eq!(yaml::from_str::<Vec<&str>>(&names).unwrap().len(), 100_002);
    assert_eq!(
        yaml::from_str::<Vec<BTreeMap<String, u8>>>(&merges)
            .unwrap()
            .len(),
        10_002
    );
}

#[test]
fn nested_anchors_cannot_multiply_the_recorded_input() {
    let many_items = ("0,".repeat(16_000), 60);
    let long_text = (format!(r#""{}\n""#, "x".repeat(1024 * 1024)), 18);

    for (content, depth) in [many_items, long_text] {
        let open: String = (0..depth).map(|i| format!("&n{i} [")).collect();
        let text = format!("{open}{content}{}", "]".repeat(depth));
        let error = yaml::from_str::<IgnoredAny>(&text).unwrap_err();

        assert!(error.to_string().contains("too large"), "{error}");
    }
}
