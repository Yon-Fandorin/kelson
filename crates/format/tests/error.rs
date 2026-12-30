//! Tests error messages and positions.

use std::error::Error as _;

use kelson_format::{Error, Format, serde::Deserialize};

#[test]
fn errors_can_cross_threads_and_have_no_parser_source() {
    fn check<T: Send + Sync + 'static>() {}

    check::<Error>();
    let error = Format::from_path("report").unwrap_err();

    assert_eq!((error.line(), error.column()), (None, None));
    assert!(error.source().is_none());
}

#[test]
fn a_parse_error_counts_characters_and_omits_surrounding_lines() {
    #[derive(Debug, Deserialize)]
    struct Counts {
        #[serde(rename = "한")]
        _count: u8,
    }

    for (extension, input, column) in [
        ("json", "{\"note\":\"other-line\",\n\"한\":?}", 5),
        ("toml", "note = 'other-line'\n\"한\" = ?", 7),
        ("yaml", "note: other-line\n한: bad", 4),
    ] {
        let Some(format) = Format::from_extension(extension) else {
            continue;
        };

        let error = format.decode::<Counts>(input).unwrap_err();
        let message = error.to_string();

        assert_eq!(error.line(), Some(2), "{message}");
        assert_eq!(error.column(), Some(column), "{message}");
        assert!(message.contains(&extension.to_uppercase()), "{message}");
        assert!(
            message.contains(&format!("line 2 column {column}")),
            "{message}"
        );
        assert!(!message.contains(['\r', '\n']), "{message}");
        assert!(!message.contains("other-line"), "{message}");
        assert!(error.source().is_none());
    }
}

#[cfg(feature = "json")]
#[test]
fn a_line_break_in_the_invalid_value_does_not_split_the_message() {
    #[derive(Debug, Deserialize)]
    enum Size {
        Small,
    }

    let error = Format::Json.decode::<Size>(r#""one\ntwo""#).unwrap_err();

    assert!(error.to_string().contains("one two"), "{error}");
}

#[cfg(feature = "json")]
#[test]
fn json_counts_the_last_character_at_end_of_input() {
    let error = Format::Json.decode::<String>("\"한").unwrap_err();

    assert_eq!((error.line(), error.column()), (Some(1), Some(2)));

    let error = Format::Json.decode::<String>("\"한\n").unwrap_err();

    assert_eq!((error.line(), error.column()), (Some(2), None));
    assert!(!error.to_string().contains("column"));
}
