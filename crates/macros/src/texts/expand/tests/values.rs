//! The values of a text: their names, their kinds and `NUMBER`.

use quote::quote;

use super::support::{Package, arguments, assert_accepted, only_error};

// Returns the fields of the message `a` as `(name, is a number, is raw)`.
fn fields(english: &str, korean: &str) -> Vec<(String, bool, bool)> {
    let analysis = Package::pair(english, korean).analyze(arguments());
    assert!(analysis.errors.is_none(), "{:?}", analysis.errors);

    analysis.variants[0]
        .fields
        .iter()
        .map(|field| (field.name.clone(), field.number, field.raw))
        .collect()
}

// Returns whether `$x` in the message `a` of `english` is a number.
fn is_number(english: &str) -> bool {
    fields(english, "a = 가\nb = 나\n-t = 다\n")[0].1
}

fn select(keys: &[&str]) -> String {
    let branches: String = keys.iter().map(|key| format!("    [{key}] 1\n")).collect();

    format!("a = {{ $x ->\n{branches}   *[other] 2\n }}\nb = B\n")
}

#[test]
fn a_number_is_what_chooses_by_count_or_goes_to_number() {
    for keys in [&["1"][..], &["one"], &["two", "few", "many"]] {
        assert!(is_number(&select(keys)), "{keys:?}");
    }

    for keys in [&["admin"][..], &["ones", "others"], &[]] {
        assert!(!is_number(&select(keys)), "{keys:?}");
    }

    assert!(is_number("a = { NUMBER($x) }\nb = B\n"));
    assert!(is_number("a = { NUMBER({ $x }) }\nb = B\n"));
    assert!(!is_number("a = { $x }\nb = B\n"));
}

// A number literal and a name cannot both match one value.
#[test]
fn a_select_chooses_by_count_or_by_name() {
    let text = select(&["0", "admin"]);
    let error = only_error(&text, "a = 가\nb = 나\n");

    assert!(error.contains("chooses a branch by name here"), "{error}");
}

#[test]
fn a_number_is_inferred_through_references() {
    // A number may pass through a message or through a term argument that the caller fills.
    assert!(is_number("a = { b }\nb = { NUMBER($x) }\n"));
    assert!(is_number("a = { -t(n: NUMBER($x)) }\nb = B\n-t = { $n }\n"));
}

#[test]
fn a_number_in_any_language_makes_the_field_a_number() {
    let fields = fields("a = { $x }\n", "a = { NUMBER($x) }\n");

    assert_eq!(fields, [("x".to_owned(), true, false)]);
}

#[test]
fn a_value_is_either_a_number_or_a_name() {
    let error = only_error(
        "a = { $x ->\n    [admin] A\n   *[other] B\n }\n",
        "a = { $x }\n    { NUMBER($x) }\n",
    );

    assert_eq!(
        error,
        "locales/en/app.ftl:1: `$x` chooses a branch by name here, but is a number at \
         locales/ko/app.ftl:2; use one kind"
    );
}

#[test]
fn values_are_fields_named_in_snake_case() {
    let fields = fields(
        "a = { $user-name } { $type } { $gen } { $count }\n",
        "a = { $type }\n",
    );

    assert_eq!(
        fields,
        [
            ("count".to_owned(), false, false),
            ("gen".to_owned(), false, true),
            ("type".to_owned(), false, true),
            ("user_name".to_owned(), false, false),
        ]
    );
}

#[test]
fn some_names_cannot_be_fields() {
    for name in ["self", "Self", "super", "crate"] {
        let text = format!("a = {{ ${name} }}\n");
        let error = only_error(&text, &text);
        assert!(error.contains("cannot name a value in Rust"), "{error}");
    }

    let text = "a = { $a-b } { $a_b }\n";
    let error = only_error(text, text);
    assert!(error.contains("both become the value `a_b`"), "{error}");
}

#[test]
fn number_takes_one_value_and_one_option() {
    let refused = |call: &str| only_error(&format!("a = {{ {call} }}\n"), "a = 가\n");

    assert!(refused("DATETIME($x)").contains("only `NUMBER` is"));
    assert!(refused("NUMBER()").contains("takes one value"));
    assert!(refused("NUMBER($x, $y)").contains("not 2"));
    assert!(refused("NUMBER($x, style: \"percent\")").contains("no option `style`"));
    assert!(refused("NUMBER($x, useGrouping: 1)").contains("\"true\" or \"false\""));
    assert!(refused("NUMBER($x, useGrouping: \"yes\")").contains("\"true\" or \"false\""));

    let error = only_error(
        "a = { NUMBER({ $x }) ->\n    [one] 1\n   *[other] 2\n }\n",
        "a = 가\n",
    );
    assert!(
        error.contains("put the number or variable in it directly"),
        "{error}"
    );
}

#[test]
fn digits_are_grouped_only_where_the_form_is_checked() {
    let text = "a = { NUMBER($x, useGrouping: \"true\") }\n";
    let errors = |tag: &str| {
        let path = format!("locales/{tag}/app.ftl");
        let package = Package::new(&[(&path, text)]);

        package.errors_with(quote!(::kelson_i18n; "locales", [#tag]))
    };

    for tag in ["en", "en-US", "es-MX", "ko", "ja", "zh-Hant-TW"] {
        assert!(errors(tag).is_empty(), "{tag}");
    }

    // Other regions of the same language group differently.
    for tag in ["de", "es", "es-ES", "en-IN", "en-ZA", "fr", "hi", "he"] {
        assert_eq!(
            errors(tag),
            [format!(
                "locales/{tag}/app.ftl:1: kelson has not checked how `{tag}` groups digits; \
                 remove `useGrouping` or set it to \"false\""
            )]
        );
    }

    let plain = "a = { NUMBER($x, useGrouping: \"false\") }\n";
    let package = Package::new(&[("locales/de/app.ftl", plain)]);
    assert!(
        package
            .errors_with(quote!(::kelson_i18n; "locales", ["de"]))
            .is_empty()
    );
}

// Fluent stores numbers as `f64` and can round values outside the safe range.
#[test]
fn a_number_in_a_file_is_one_that_fluent_holds() {
    let held = "a = { 9007199254740991 } { -9007199254740991 } { 1.50 }\n";
    assert_accepted(held, held);
    let boundary = "a = { 9007199254740991.0 } { -9007199254740991.0 }\n";
    assert_accepted(boundary, boundary);
    for text in [
        "a = { 9007199254740991.1 }\n",
        "a = { 9007199254740991.9 }\n",
        "a = { -9007199254740991.1 }\n",
        "a = { -9007199254740991.9 }\n",
        "a = { 9007199254740992 }\n",
        "a = { -9007199254740993 }\n",
        "a = { 12345678901234567890123 }\n",
        "a = { 9007199254740992.5 }\n",
        "a = { NUMBER(9007199254740993) }\n",
        "a = { -t(n: 9007199254740993) }\n-t = { $n }\n",
        "a = { $x ->\n    [9007199254740993] 1\n   *[other] 2\n }\n",
    ] {
        let error = only_error(text, "a = 가\n");
        assert!(
            error.contains("beyond ±(2⁵³−1), where Fluent can lose precision. Write it as text."),
            "{text}: {error}"
        );
    }

    // A decimal literal cannot select a branch by a whole number.
    for text in [
        "a = { 1.0 ->\n    [1] 1\n   *[other] 2\n }\n",
        "a = { NUMBER(1.0) ->\n    [1] 1\n   *[other] 2\n }\n",
    ] {
        let error = only_error(text, "a = 가\n");
        assert!(
            error.contains("`1.0` has a decimal point"),
            "{text}: {error}"
        );
    }
}

#[test]
fn numbers_with_a_named_default_are_counts() {
    assert!(is_number(
        "a = { $x ->\n    [0] 1\n   *[more] 2\n }\nb = B\n"
    ));
}

#[test]
fn a_number_has_at_most_nineteen_digits_after_the_point() {
    assert_accepted("a = { 0.1234567890123456789 }\n", "a = 가\n");
    let error = only_error("a = { 0.12345678901234567890 }\n", "a = 가\n");

    assert!(error.contains("more than 19 digits"), "{error}");
}
