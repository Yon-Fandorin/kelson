//! Checks which languages supply translations and which entries they reuse.

use std::ptr;

#[cfg(feature = "texts")]
use super::fallbacks;
use super::{Language, stand_ins};
use crate::Languages;

// Returns the tags of `languages`.
fn names(languages: &[Language]) -> Vec<&str> {
    languages.iter().map(|language| language.as_str()).collect()
}

// These languages stand in for a text that a partial language leaves out.
#[cfg(feature = "texts")]
#[test]
fn fallbacks_are_the_listed_parents_and_then_the_default() {
    let languages = Languages::new([
        "en",
        "de",
        "de-fonipa",
        "de-1901",
        "de-valencia",
        "de-1901-fonipa-valencia",
    ])
    .unwrap();
    let language = languages.for_tag("de-1901-fonipa-valencia");

    // The most specific parents come first. The listed order breaks ties.
    assert_eq!(
        names(&fallbacks(languages, language)),
        ["de-fonipa", "de-1901", "de-valencia", "de", "en"]
    );
}

// A translation source gets each stand-in, and may render in one, which asks for its stand-ins.
#[test]
fn the_stand_ins_of_a_stand_in_are_languages_made_before() {
    let languages = Languages::new(["pt-BR", "ko-KR"]).unwrap();
    let first = stand_ins(languages.for_tag("ko"));
    assert_eq!(names(first), ["ko-KR", "ko", "pt-BR", "pt"]);
    // A listed language stands in as itself.
    assert!(ptr::eq(first[2].0, languages.default_language().0));

    for &stand_in in first {
        for again in stand_ins(stand_in) {
            assert!(first.iter().any(|one| ptr::eq(one.0, again.0)), "{again}");
        }
    }
}
