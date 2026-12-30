//! The plural categories that the functions which `texts!` generates choose. The expected letters
//! are those of `Intl.PluralRules` of Node 24.16 (CLDR 48) for the categories that each file uses:
//! `z` for `zero`, `o` for `one`, `t` for `two`, `f` for `few`, `m` for `many` and `x` for the
//! default. A file of `tests/plurals` uses every category that its language may use.

#![cfg(feature = "texts")]

mod text {
    kelson_i18n::texts!(
        "tests/plurals",
        [
            "en", "af", "ja", "ak", "se", "hr", "fil", "sl", "cs", "is", "ksh", "ru", "cy", "ga",
            "gd", "gv", "pl", "shi", "tzm", "da", "ar", "be", "br", "ca", "es", "fr", "he", "it",
            "kw", "lt", "lv", "mo", "mt", "pt", "pt-PT", "ro"
        ]
    );
}

use kelson_i18n::{Catalog, Value};
use text::Text;

const INTEGERS: [i64; 24] = [
    0, 1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 14, 19, 20, 21, 22, 25, 101, 102, 103, 111, 112, 101_000,
    1_000_000,
];

// Numbers with a fraction, which only an argument of an error has.
const FRACTIONS: [f64; 12] = [
    0.1,
    0.5,
    1.5,
    2.5,
    0.01,
    1.02,
    2.1,
    5.5,
    11.5,
    21.1,
    100.5,
    1_000_000.5,
];

// The letters for `INTEGERS` and for `FRACTIONS`.
const EXPECTED: &[(&str, &str, &str)] = &[
    ("en", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("af", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("ja", "xxxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("ak", "ooxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("se", "xotxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("hr", "xofffxxxxxxxxxofxoffxxxx", "oxxxofoxxoxx"),
    ("fil", "ooooxoxooooxxooooooooooo", "oooooooooooo"),
    ("sl", "xotffxxxxxxxxxxxxotfxxxx", "ffffffffffff"),
    ("cs", "xofffxxxxxxxxxxxxxxxxxxx", "mmmmmmmmmmmm"),
    ("is", "xoxxxxxxxxxxxxoxxoxxxxxx", "xxxxxxxxxxxx"),
    ("ksh", "zoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("ru", "mofffmmmmmmmmmofmoffmmmm", "xxxxxxxxxxxx"),
    ("cy", "zotfxxmxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("ga", "xotffffmmxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("gd", "xotffffffotffxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("gv", "fotxxxxxxotxxfotxotxotff", "mmmmmmmmmmmm"),
    ("pl", "mofffmmmmmmmmmmfmmffmmmm", "xxxxxxxxxxxx"),
    ("shi", "oofffffffxxxxxxxxxxxxxxx", "ooxxoxxxxxxx"),
    ("tzm", "ooxxxxxxxooooooooxxxxxxx", "xxxxxxxxxxxx"),
    ("da", "xoxxxxxxxxxxxxxxxxxxxxxx", "oooxooxxxxxx"),
    ("ar", "zotxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("be", "xoxxxxxxxxxxxxoxxoxxxxxx", "xxxxxxxxxxxx"),
    ("br", "xotxxxxxxxxxxxotxotxxxxm", "xxxxxxxxxxxx"),
    ("ca", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("es", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("fr", "ooxxxxxxxxxxxxxxxxxxxxxx", "oooxooxxxxxx"),
    ("he", "xotxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("it", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("kw", "zoxfxxxxxxxxxxmxxmxfxxxx", "xxxxxxxxxxxx"),
    ("lt", "xxxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("lv", "xoxxxxxxxxxxxxoxxoxxxxxx", "xxxxxxxxxxxx"),
    ("mo", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("mt", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("pt", "ooxxxxxxxxxxxxxxxxxxxxxx", "oooxooxxxxxx"),
    ("pt-PT", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
    ("ro", "xoxxxxxxxxxxxxxxxxxxxxxx", "xxxxxxxxxxxx"),
];

#[test]
fn chooses_the_categories_of_cldr_48() {
    for &(tag, integers, fractions) in EXPECTED {
        let language = text::languages().for_tag(tag);
        assert_eq!(language.as_str(), tag);

        let chosen: String = INTEGERS
            .iter()
            .map(|&n| language.text(Text::Count { n }).into_owned())
            .collect();
        assert_eq!(chosen, integers, "{tag}");

        let chosen: String = FRACTIONS
            .iter()
            .filter_map(|&n| {
                text::all().message(language, "amount", None, &[("n", Value::Float(n))])
            })
            .collect();
        assert_eq!(chosen, fractions, "{tag}");
    }
}
