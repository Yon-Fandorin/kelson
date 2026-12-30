//! How a file that does not parse is reported.

use quote::quote;

use super::support::{Package, assert_accepted, only_error};

// The message starts on its own line, even where Fluent finds the mistake further down.
#[test]
fn a_syntax_error_names_the_message_on_one_line() {
    let refused = |english: &str| only_error(english, "a = 가\n");

    assert_eq!(
        refused("a = { $x\n"),
        "locales/en/app.ftl:1: syntax error in `a`: Expected a token starting with \"}\""
    );
    assert_eq!(
        refused("b = B\n\n-t = { $x ->\n    [one] 1\n    [two] 2\n }\n"),
        "locales/en/app.ftl:3: syntax error in `-t` on line 6: The select expression must have a \
         default variant"
    );
    assert_eq!(
        refused("a = { $x -> *[other] 1 }\n"),
        "locales/en/app.ftl:1: syntax error in `a`: expected a new line"
    );
    assert_eq!(
        refused("a =\n    A\nsecond line\n"),
        "locales/en/app.ftl:3: syntax error in `second`: Expected a token starting with \"=\"; a \
         message is `key = value`, and a line that continues one is indented"
    );
}

#[test]
fn a_key_starts_with_a_letter() {
    for (text, key) in [
        ("404 = x\n", "404"),
        ("인사 = x\n", "인사"),
        ("a.b = x\n", "a.b"),
        ("_a = x\n", "_a"),
        ("= x\n", "="),
    ] {
        assert_eq!(
            only_error(text, "a = 가\n"),
            format!(
                "locales/en/app.ftl:1: `{key}` is not a key: a key starts with an ASCII letter and \
                 holds only ASCII letters, digits, `-` and `_`"
            )
        );
    }
}

#[test]
fn a_bad_unicode_escape_beside_other_letters_does_not_panic() {
    let error = only_error("a = { \"\\uAB가\" }\n", "a = 가\n");

    assert!(error.starts_with("locales/en/app.ftl:1: "), "{error}");
}

#[test]
fn a_syntax_error_in_an_attribute_names_it() {
    assert_eq!(
        only_error("a = A\n-t = T\n    .gender = { $x\n", "a = 가\n"),
        "locales/en/app.ftl:3: syntax error in `.gender`: Expected a token starting with \"}\""
    );
}

#[test]
fn a_tab_is_named_as_the_mistake() {
    for (text, line) in [
        ("a = A\n\t\nb = B\n", 2),
        ("hello =\n\tHi\n", 2),
        ("hello =\n    Hi\n\tthere\n", 3),
        (
            "a = { $x ->\n    [one] 1\n\t[two] 2\n   *[other] 3\n }\n",
            3,
        ),
    ] {
        let errors = Package::pair(text, text).errors();
        assert_eq!(
            errors[0],
            format!(
                "locales/en/app.ftl:{line}: a tab starts this line, and Fluent indents with spaces \
                 only; replace the tab with spaces"
            ),
            "{text:?}"
        );
    }
}

// Fluent reads such a file, and only the parser of `texts!` reports what is left of it.
#[test]
fn spaces_at_the_end_of_a_file_are_no_mistake() {
    for text in ["a = A\n# About.\n   ", "a = A\n\n  \n   "] {
        assert_accepted(text, text);
    }
}

#[test]
fn a_mistake_in_one_file_keeps_the_messages_of_another() {
    let package = Package::new(&[
        ("locales/en/a.ftl", "a = A\nx = {\n"),
        (
            "locales/en/b.ftl",
            "b = 한글 { \"\\u00e9\" }\n# About.\n   ",
        ),
    ]);

    let analysis = package.analyze(quote!(::kelson_i18n; "locales", ["en"]));
    let errors = analysis.errors.expect("a syntax error in the first file");
    assert!(errors.to_string().starts_with("locales/en/a.ftl:2: "));
    assert_eq!(errors.into_iter().count(), 1);

    let names: Vec<_> = analysis
        .variants
        .iter()
        .map(|variant| variant.name.as_str())
        .collect();
    assert_eq!(names, ["A", "B"]);
}

#[test]
fn a_mistake_keeps_the_other_messages_of_a_file_with_a_valid_escape() {
    let package = Package::new(&[("locales/en/a.ftl", "q = 한글 { \"\\u00e9\" }\nx = {\n")]);

    let analysis = package.analyze(quote!(::kelson_i18n; "locales", ["en"]));
    let errors = analysis
        .errors
        .expect("a syntax error in the second message");
    assert!(errors.to_string().starts_with("locales/en/a.ftl:2: "));
    assert_eq!(errors.into_iter().count(), 1);

    let names: Vec<_> = analysis
        .variants
        .iter()
        .map(|variant| variant.name.as_str())
        .collect();
    assert_eq!(names, ["Q"]);
}

#[test]
fn a_bad_escape_at_the_end_of_a_line_is_one_line() {
    let error = only_error("a = { \"\\u00\n\" }\n", "a = 가\n");

    assert!(!error.contains('\n'), "{error:?}");
}
