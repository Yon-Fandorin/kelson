//! How much one message may hold.

use quote::quote;

use super::support::{Package, assert_accepted, only_error};

#[test]
fn a_text_stays_within_the_placeables_of_fluent() {
    let ten = "{ x }".repeat(10);
    let within = format!("x = X\na = {ten}{ten}{ten}{ten}\n");
    assert_accepted(&within, &within);

    let over = format!("x = X\ny = {ten}\na = {}\n", "{ y }".repeat(10));
    let error = only_error(&over, &within.replace("a = ", "y = Y\na = "));
    assert!(
        error.contains("Fluent's limit of 100 placeables"),
        "{error}"
    );
}

#[test]
fn the_placeable_limit_counts_references_inside_number() {
    let references = "{ x }".repeat(9);
    let calls = "{ NUMBER(y) }".repeat(10);
    let hundred = format!("x = X\ny = {references}\na = {calls}");
    assert_accepted(&hundred, &hundred);

    let error = only_error(&format!("{hundred}{{ x }}"), &hundred);
    assert!(
        error.contains("Fluent's limit of 100 placeables"),
        "{error}"
    );
}

// 70 levels would hold 2⁷⁰ placeables, more than `usize` counts.
#[test]
fn a_chain_with_more_placeables_than_can_be_counted_is_refused() {
    let mut text = String::new();
    for index in 0..70 {
        let next = index + 1;
        text.push_str(&format!("m{index} = {{ m{next} }}{{ m{next} }}\n"));
    }

    text.push_str("m70 = x\n");
    let errors = Package::new(&[("locales/en/app.ftl", &text)])
        .errors_with(quote!(::kelson_i18n; "locales", ["en"]));

    assert!(
        errors
            .iter()
            .all(|error| error.contains("Fluent's limit of 100 placeables")),
        "{errors:?}"
    );
    assert!(!errors.is_empty());
}

#[test]
fn only_the_longest_branch_counts() {
    let branch = "{ x }".repeat(30);
    let text = format!(
        "x = X\na = {{ $n ->\n    [1] {branch}\n    [2] {branch}\n    [3] {branch}\n   \
         *[other] {branch}\n }}\n"
    );

    assert_accepted(&text, &text);
}

// Returns messages `m0` to `m19`, each of which shows the next twice, in two branches, and `m20`,
// which shows `leaf`. `m0` written out would hold the leaf 2²⁰ times.
fn doubling(leaf: &str) -> String {
    let mut text = String::new();
    for index in 0..20 {
        let next = index + 1;
        text.push_str(&format!(
            "m{index} = {{ $n ->\n    [1] {{ m{next} }}\n   *[other] {{ m{next} }}\n }}\n"
        ));
    }

    text.push_str(&format!("m20 = {leaf}\n"));

    text
}

fn errors_in_english(text: &str) -> Vec<String> {
    Package::new(&[("locales/en/app.ftl", text)])
        .errors_with(quote!(::kelson_i18n; "locales", ["en"]))
}

// The 100 placeables of Fluent count only the longest branch of a select.
#[test]
fn a_message_that_grows_past_the_limit_is_refused() {
    let errors = errors_in_english(&doubling("leaf"));

    assert!(
        errors[0].starts_with(
            "locales/en/app.ftl:1: `m0` grows past 64 KiB once its references and terms are in \
             place, counting every branch that stays; shorten it"
        ),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .all(|error| error.contains("grows past 64 KiB"))
    );
}

#[test]
fn a_message_may_hold_64_kib() {
    let most = "x".repeat(64 * 1024);

    assert!(errors_in_english(&format!("a = {most}\n")).is_empty());
    assert_eq!(errors_in_english(&format!("a = {most}x\n")).len(), 1);
}

// Uncounted, a long string could be written out as often as the placeables allow.
#[test]
fn a_string_literal_counts_towards_the_limit() {
    let most = "x".repeat(64 * 1024);

    assert_eq!(
        errors_in_english(&format!("a = {{ \"{most}\" }}\n")).len(),
        1
    );
}

// A placeable counts as a byte, so that what writes nothing is bounded too.
#[test]
fn a_placeable_counts_towards_the_limit() {
    let most = "x".repeat(64 * 1024 - 1);

    assert!(errors_in_english(&format!("a = {most}{{ \"\" }}\n")).is_empty());
    assert_eq!(
        errors_in_english(&format!("a = {most}x{{ \"\" }}\n")).len(),
        1
    );
}

// Returns what an error message reports whose default, the first branch, has the key `default`
// and holds 40 KiB, so that it is too long if it is written twice.
fn long_default_first(default: &str, later: &[&str]) -> Vec<String> {
    let long = "x".repeat(40 * 1024);
    let later: String = later.iter().map(|key| format!("    [{key}] y\n")).collect();
    let errors = format!("e = {{ $n ->\n   *[{default}] {long}\n{later} }}\n");

    Package::new(&[
        ("locales/pt/app.ftl", ""),
        ("locales/pt/errors.ftl", &errors),
    ])
    .errors_with(quote!(::kelson_i18n; "locales", ["pt"]))
}

#[test]
fn a_default_is_written_twice_only_where_a_later_branch_could_take_its_number() {
    for (default, later) in [
        ("1", &["2"][..]),
        ("one", &["two", "few"]),
        ("x", &["5", "other"]),
    ] {
        let errors = long_default_first(default, later);
        assert!(errors.is_empty(), "{default} {later:?}: {errors:?}");
    }

    // A category may follow its number, and a number its category.
    for (default, later) in [("1", &["two"][..]), ("other", &["5", "x"])] {
        let errors = long_default_first(default, later);
        assert_eq!(errors.len(), 1, "{default} {later:?}: {errors:?}");
    }
}

#[test]
fn a_text_that_a_term_argument_repeats_counts_each_time() {
    let value = "x".repeat(2000);
    let uses = "{ $x }".repeat(40);
    let text = format!("big = {value}\n-t = {uses}\na = {{ -t(x: big) }}\n");

    let errors = errors_in_english(&text);

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("`a` grows past"), "{errors:?}");
}

#[test]
fn an_error_message_has_the_limit_too() {
    let value = "x".repeat(64 * 1024);
    let errors = Package::new(&[
        ("locales/en/app.ftl", ""),
        (
            "locales/en/errors.ftl",
            &format!("order-gone = Gone\n    .help = {value}x\n"),
        ),
    ])
    .errors_with(quote!(::kelson_i18n; "locales", ["en"]));

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("locales/en/errors.ftl:2: `order-gone.help` grows past"),
        "{errors:?}"
    );
}
