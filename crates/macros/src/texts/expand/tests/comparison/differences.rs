//! Where a compiled message is meant to show something other than Fluent. All but one happen only
//! to a message of `errors.ftl`, whose arguments the program does not check. The one about a number
//! among names reaches texts too.

use kelson_i18n::Value;

use super::both::Both;

// Returns what the error message `e` shows compiled and in Fluent with `args`.
fn render(
    tag: &'static str,
    errors: &str,
    args: &[(&str, Value<'_>)],
) -> (Option<String>, Option<String>) {
    let both = Both::new(tag, "", errors).unwrap_or_else(|errors| panic!("{errors:?}"));

    (
        both.error("e", None, args),
        both.reference.message("e", None, args),
    )
}

fn some(text: &str) -> Option<String> {
    Some(text.to_owned())
}

// Fluent evaluates what only an unused part of a message needs, and gives up without it.
#[test]
fn an_argument_that_only_an_unused_part_needs_may_be_missing() {
    let unread = "-t = T\ne = { -t(x: NUMBER($m)) }\n";
    assert_eq!(render("en", unread, &[]), (some("T"), None));

    let unchosen = "-t = { $k ->\n    [a] { $x }\n   *[b] b\n }\n\
                    e = { -t(k: \"b\", x: NUMBER($m)) }\n";
    assert_eq!(render("en", unchosen, &[]), (some("b"), None));

    let nothing_to_choose = "e = { $m ->\n   *[other] x\n }\n";
    assert_eq!(render("en", nothing_to_choose, &[]), (some("x"), None));

    // What is shown or chosen by is needed.
    let needed = "e = { $m ->\n    [1] one\n   *[other] x\n }\n";
    assert_eq!(render("en", needed, &[]), (None, None));
}

// Beside a name, such as `[male]`, the checks compare no category, so a number takes `[other]` or
// not by the rules of CLDR 48 and not by those of Fluent.
#[test]
fn a_number_among_names_takes_the_category_of_cldr_48() {
    let errors = "e = { $n ->\n    [male] he\n    [other] other\n   *[x] x\n }\n";
    let n = [("n", Value::Integer(103))];

    assert_eq!(render("ar", errors, &n), (some("x"), some("other")));
}

// A text reaches such a select through a term or a number that its file writes.
#[test]
fn a_number_among_names_in_a_text_takes_the_category_of_cldr_48() {
    let select = "{ $n ->\n    [male] he\n    [other] other\n   *[x] x\n }\n";
    let app = format!("-t = {select}m = {{ -t(n: NUMBER($n)) }}\n");
    let both = Both::new("es", &app, "").unwrap_or_else(|errors| panic!("{errors:?}"));
    let n = [("n", Value::Integer(1_000_000))];

    assert_eq!(both.text("m", &n), "x");
    assert_eq!(both.reference.message("m", None, &n), some("other"));

    // CLDR has no rule for `qaa`, where every number is `other`, and Fluent takes that of English.
    let written = "m = { 1 ->\n    [male] he\n    [other] other\n   *[x] x\n }\n";
    let both = Both::new("qaa", written, "").unwrap_or_else(|errors| panic!("{errors:?}"));

    assert_eq!(both.text("m", &[]), "other");
    assert_eq!(both.reference.message("m", None, &[]), some("x"));
}

// Fluent reads `NaN` and `inf` as numbers, and its rules give some of them `one`.
#[test]
fn nan_and_infinity_take_the_default() {
    let errors = "e = { $n ->\n    [one] one\n   *[other] other\n }\n";

    for tag in ["hi", "am", "fil"] {
        let nan = [("n", Value::Float(f64::NAN))];
        assert_eq!(
            render(tag, errors, &nan),
            (some("other"), some("one")),
            "{tag}"
        );
    }

    let infinity = [("n", Value::Float(f64::INFINITY))];
    assert_eq!(
        render("fil", errors, &infinity),
        (some("other"), some("one"))
    );

    let names = "e = { $n ->\n    [NaN] name\n    [inf] name\n   *[other] number { $n }\n }\n";
    let both = Both::new("en", "", names).unwrap();
    for (number, name) in [(f64::NAN, "NaN"), (f64::INFINITY, "inf")] {
        assert_eq!(
            both.error("e", None, &[("n", Value::Float(number))]),
            Some(format!("number {name}"))
        );
        assert_eq!(
            both.error("e", None, &[("n", Value::Text(name.into()))]),
            some("name")
        );
    }
}

// A whole `f64` from 2⁵³ on is shown with the fewest digits that give it back, which may end
// otherwise than its exact value. It chooses by the digits that are shown, and Fluent by the exact
// value, or from 2⁶⁴ on by the largest `u64`.
#[test]
fn a_huge_float_chooses_by_the_digits_that_it_shows() {
    let errors = "e = { $n ->\n    [few] few { $n }\n   *[other] other { $n }\n }\n";
    let shown = |number: f64| render("gv", errors, &[("n", Value::Float(number))]);

    // 2⁶⁰ is 1152921504606846976.
    assert_eq!(
        shown(1_152_921_504_606_846_976.0),
        (
            some("few 1152921504606847000"),
            some("other 1152921504606847000")
        )
    );
    assert_eq!(
        shown(1e20),
        (
            some("few 100000000000000000000"),
            some("other 100000000000000000000")
        )
    );

    // `ar` has other categories for all numbers but those that end in 00 to 02.
    let errors = "e = { $n ->\n    [male] he\n    [other] other\n   *[x] x\n }\n";
    let shown = |number: f64| render("ar", errors, &[("n", Value::Float(number))]).0;
    assert_eq!(shown(2e19), some("other"));
    assert_eq!(shown(18_446_744_073_709_552_e3), some("other"));
    assert_eq!(shown(1.234_567_890_123_456_7e25), some("other"));
}
