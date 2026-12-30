//! The tables against the data of CLDR. A language that a release no longer lists would choose
//! `other` for every number, without a mistake in a file.

use super::{DIFFERING, DIFFERING_DECIMALS, MATCHING, WITH_ZERO};
use crate::texts::cldr::Rule;

#[test]
fn every_language_of_the_tables_has_a_rule() {
    let languages = MATCHING
        .iter()
        .chain(DIFFERING.iter().map(|(language, _)| language))
        .chain(DIFFERING_DECIMALS)
        .chain(WITH_ZERO);
    for language in languages {
        assert!(Rule::of(language).is_some(), "no rule for {language}");
    }
}
