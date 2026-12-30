//! Checks the variants that survive expansion and the documentation they carry.

use quote::quote;

use super::support::{Package, arguments, only_error};

#[test]
fn variants_follow_the_default_language() {
    let package = Package::pair(
        "tasks-left = { $count ->\n    [one] One { x }\n   *[other] { $count }\n}\nx = X\n",
        "tasks-left = { $count }개\nx = 엑스\n",
    );

    let analysis = package.analyze(arguments());

    let variants: Vec<_> = analysis
        .variants
        .iter()
        .map(|variant| (variant.name.as_str(), variant.referenced))
        .collect();
    assert_eq!(variants, [("TasksLeft", false), ("X", true)]);
}

#[test]
fn keys_that_become_one_variant_are_refused() {
    let error = only_error(
        "cart-count = 1\ncart_count = 2\n",
        "cart-count = 1\ncart_count = 2\n",
    );

    assert_eq!(
        error,
        "locales/en/app.ftl:2: `cart_count` and `cart-count` (locales/en/app.ftl:1) both become \
         the variant `CartCount`; rename one"
    );
}

#[test]
fn a_key_cannot_become_self() {
    let error = only_error("self = Me\n", "self = 나\n");

    assert!(error.contains("would be the variant `Self`"), "{error}");
}

#[test]
fn a_reference_in_any_language_marks_a_message_as_used() {
    let package = Package::pair("a = A\nb = B\n", "a = { b }\nb = 나\n");

    let analysis = package.analyze(arguments());

    let variants: Vec<_> = analysis
        .variants
        .iter()
        .map(|variant| (variant.name.as_str(), variant.referenced))
        .collect();
    assert_eq!(variants, [("A", false), ("B", true)]);
}

#[test]
fn a_term_marks_the_messages_it_shows_as_used() {
    let package = Package::new(&[("locales/en/app.ftl", "x = X\n-y = { x }\n")]);

    let analysis = package.analyze(quote!(::kelson_i18n; "locales", ["en"]));

    assert!(analysis.variants[0].referenced);
}

#[test]
fn the_documentation_shows_each_translation() {
    let package = Package::pair(
        "-b = K\n# About a.\na = { $n ->\n    [one] One `x`\n   *[other]\n{ $n }\n }\n\nc = C\n",
        "a =\n    첫 줄\n      둘째 줄\n\n# 다음.\nc = \u{202e}\u{2068}다\u{2069}\n",
    );

    let analysis = package.analyze(arguments());

    let docs: Vec<&str> = analysis
        .variants
        .iter()
        .map(|variant| variant.doc.as_str())
        .collect();
    assert_eq!(
        docs[0],
        "`a` in `locales/en/app.ftl:3`.\n\n`en`:\n\n```ftl\n{ $n ->\n    [one] One `x`\n   \
         *[other]\n{ $n }\n }\n```\n\n`ko`:\n\n```ftl\n첫 줄\n  둘째 줄\n```"
    );
    // A character that reorders the text around it is written out.
    assert_eq!(
        docs[1],
        "`c` in `locales/en/app.ftl:9`.\n\n`en`:\n\n```ftl\nC\n```\n\n`ko`:\n\n```ftl\n\
         \\u{202e}\\u{2068}다\\u{2069}\n```"
    );
}

#[test]
fn a_fence_is_longer_than_the_backticks_inside() {
    let package = Package::new(&[("locales/en/app.ftl", "a =\n    ```\n    x\n")]);

    let analysis = package.analyze(quote!(::kelson_i18n; "locales", ["en"]));

    assert!(analysis.variants[0].doc.contains("````ftl\n```\nx\n````"));
}

#[test]
fn errors_do_not_remove_the_other_variants() {
    let analysis = Package::pair("a = A\nb = { c }\n", "a = 가\nb = 나\n").analyze(arguments());

    assert!(analysis.errors.is_some());
    assert_eq!(analysis.variants.len(), 2);
}

// A mistake keeps the values of its variant, so that the uses of the variant still compile.
#[test]
fn a_mistake_keeps_the_other_values() {
    let analysis = Package::pair(
        "a = { $x } { missing } { -gone(n: 1) } { DATETIME($y) } { NUMBER($n, style: \"x\") }\n\
         b = { c } { $v }\nc = { b } { $w }\n",
        "a = { $x }\nb = 나\nc = 다\n",
    )
    .analyze(arguments());

    let fields: Vec<Vec<&str>> = analysis
        .variants
        .iter()
        .map(|variant| {
            variant
                .fields
                .iter()
                .map(|field| field.name.as_str())
                .collect()
        })
        .collect();
    assert_eq!(
        fields,
        [vec!["n", "x", "y"], vec!["v", "w"], vec!["v", "w"]]
    );
}
