//! A partial language leaves messages out, and its parent and the default stand in.

#![cfg(feature = "texts")]

use kelson_i18n::t;

mod text {
    kelson_i18n::texts!("tests/partial", ["ko", "en"], partial = ["en-GB"],);
}

use text::Text;

#[test]
fn a_parent_stands_in_for_a_missing_message() {
    let british = text::languages().for_tag("en-GB");

    assert_eq!(british.text(Text::Color), "Colour");
    assert_eq!(british.text(Text::Size), "Size");
    // The whole message comes from the parent, with the parent's references.
    assert_eq!(t!(british, Text::Label, count = 2), "2 x Color");
    assert_eq!(t!(british, Text::Label, count = 1), "One Color");
}

#[test]
fn partial_languages_are_listed_last() {
    let tags: Vec<&str> = text::languages()
        .iter()
        .map(|language| language.as_str())
        .collect();

    assert_eq!(tags, ["ko", "en", "en-GB"]);
}
