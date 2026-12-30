//! Which texts have a constant in `Fixed`.

use quote::quote;

use super::support::{Package, arguments};

// Returns the names of the constants of `Fixed` for English and Korean, with Japanese partial.
fn constants(package: &Package) -> Vec<String> {
    package
        .code(quote!(::kelson_i18n; "locales", ["en", "ko"], partial = ["ja"], fixed))
        .split("pub const ")
        .skip(1)
        .filter_map(|rest| rest.split(' ').next())
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_text_that_every_language_holds_as_words_has_a_constant() {
    let english = "\
-brand = Kelson
-platform = { $os ->
    [mac] Command
   *[other] Control
 }
words = Words
term = { -brand } { -platform(os: \"mac\") }
reference = { words }!
error-reference = { order-not_found }
lines =
    One
    two
tab = { \"\\u0009\" }
missing-in-partial = Here
value = { $x }
left-out = { $x }
only-chooses = { $x ->
   *[other] Same
 }
through-reference = { value }
below-tab-in-default = { \"\\u0008\" }
below-tab-in-another = Words
below-tab-in-partial = Words
";
    let korean = "\
words = 말
term = 말
reference = 말
error-reference = 말
lines = 말
tab = 말
missing-in-partial = 말
value = { $x }
left-out = 말
only-chooses = 말
through-reference = 말
below-tab-in-default = 말
below-tab-in-another = { \"\\u0001\" }
below-tab-in-partial = 말
";
    let package = Package::new(&[
        ("locales/en/app.ftl", english),
        ("locales/en/errors.ftl", "order-not_found = Not found\n"),
        ("locales/ko/app.ftl", korean),
        (
            "locales/ja/app.ftl",
            "below-tab-in-partial = { \"\\u0000\" }\n",
        ),
    ]);

    assert_eq!(
        constants(&package),
        [
            "ErrorReference",
            "Lines",
            "MissingInPartial",
            "Reference",
            "Tab",
            "Term",
            "Words",
        ]
    );
}

// A mistake keeps the constants, so that the uses of them still compile.
#[test]
fn a_mistake_keeps_the_constants() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\nb = { c }\n"),
        ("locales/ko/app.ftl", "a = 가\nb = 나\n"),
        ("locales/ja/app.ftl", ""),
    ]);

    assert_eq!(constants(&package), ["A", "B"]);
}

#[test]
fn without_the_option_there_is_no_fixed() {
    let code = Package::pair("a = A\n", "a = 가\n").code(arguments());

    assert!(!code.contains("Fixed"), "{code}");
}
