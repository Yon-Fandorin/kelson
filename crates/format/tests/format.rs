//! Tests format selection, stored format names and round trips.

use std::collections::BTreeMap;

use kelson_format::{
    Format,
    serde::{Deserialize, Serialize},
};

#[test]
fn extensions_select_only_enabled_formats() {
    for (extension, name, enabled) in [
        ("JsOn", "json", cfg!(feature = "json")),
        ("TOML", "toml", cfg!(feature = "toml")),
        ("Yaml", "yaml", cfg!(feature = "yaml")),
        ("yMl", "yaml", cfg!(feature = "yaml")),
    ] {
        let format = Format::from_extension(extension);
        let path = Format::from_path(format!("reports/today.{extension}"));
        if enabled {
            let selected = path.unwrap();

            assert_eq!(format, Some(selected));
            assert_eq!(selected.extension(), name);
            #[cfg(feature = "json")]
            assert_eq!(
                Format::Json.encode(&selected).unwrap(),
                format!(r#""{name}""#)
            );
        } else {
            let error = path.unwrap_err();

            assert_eq!(format, None);
            assert!(error.to_string().contains(&format!("{name} feature")));
        }
    }
}

#[test]
fn unknown_and_missing_extensions_have_no_format() {
    assert_eq!(Format::from_extension("xml"), None);
    assert!(Format::from_path("report.xml").is_err());
    assert!(Format::from_path("dir.json/report").is_err());
}

#[test]
fn nested_values_and_text_round_trip_in_each_format() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Document {
        format: Format,
        items: Vec<Item>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Item {
        labels: BTreeMap<String, String>,
    }

    let labels = ["yes", "0755", "<<", "---", "one\ntwo\n", "\0\t\u{1b}"]
        .map(|s| (s.to_owned(), s.to_owned()));

    for format in ["json", "toml", "yaml"]
        .into_iter()
        .filter_map(Format::from_extension)
    {
        let item = Item {
            labels: BTreeMap::from(labels.clone()),
        };
        let document = Document {
            format,
            items: vec![item],
        };
        let text = format.encode(&document).unwrap();

        assert_eq!(format.decode::<Document>(text).unwrap(), document);
    }
}

#[cfg(feature = "json")]
#[test]
fn json_preserves_the_last_digit_of_finite_floats() {
    let values = [985.6906946328695, 1.0000000000000007];
    let text = Format::Json.encode(&values[..]).unwrap();

    assert_eq!(Format::Json.decode::<[f64; 2]>(text).unwrap(), values);
}
