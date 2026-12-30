//! Checks message keys and references within a language.

use super::support::{Package, only_error};

#[test]
fn a_key_is_defined_once_in_a_language() {
    let package = Package::new(&[
        ("locales/en/a.ftl", "a = A\n"),
        ("locales/en/b.ftl", "a = B\n"),
        ("locales/ko/a.ftl", "a = 가\n"),
    ]);
    assert_eq!(
        package.errors(),
        ["locales/en/b.ftl:1: `a` is already defined at locales/en/a.ftl:1; keep one of them"]
    );

    let error = only_error("a = A\n-a = B\n", "a = 가\n");
    assert!(error.contains("`-a` is already defined"), "{error}");
}

#[test]
fn a_reference_resolves_in_its_own_language() {
    let error = only_error("a = { b }\nb = B\n", "a = { c }\nb = 나\n");
    assert_eq!(
        error,
        "locales/ko/app.ftl:1: `ko` has no `c`; define it in the `ko` folder, or write `{ $c }` for \
         a value"
    );

    let error = only_error("a = { -brand }\n-brand = K\n", "a = { -brand }\n");
    assert!(error.contains("`ko` has no `-brand`"), "{error}");

    let error = only_error(
        "a = { -brand.x ->\n   *[other] K\n }\n-brand = K\n",
        "a = 가\n",
    );
    assert!(error.contains("`en` has no `-brand.x`"), "{error}");

    let error = only_error("a = { b.title }\nb = B\n", "a = 가\nb = 나\n");
    assert!(error.contains("since a text has no attributes"), "{error}");
}

#[test]
fn references_cannot_form_a_cycle() {
    let error = only_error("a = { a }\n", "a = 가\n");
    assert!(error.contains("`a` refers to itself"), "{error}");

    // The message names the references on the way.
    let errors = Package::pair("a = { b }\nb = { a }\n", "a = 가\nb = 나\n").errors();
    assert_eq!(
        errors,
        [
            "locales/en/app.ftl:2: `a` refers to itself through a -> b; remove one of the \
             references",
            "locales/en/app.ftl:1: `b` refers to itself through b -> a; remove one of the \
             references",
        ]
    );

    let error = only_error("a = A\n-x = { -x }\n", "a = 가\n");
    assert!(error.contains("`-x` refers to itself"), "{error}");
}

#[test]
fn a_text_has_no_attributes() {
    let error = only_error("a = A\n    .title = T\n", "a = 가\n");

    assert_eq!(
        error,
        "locales/en/app.ftl:2: `a.title` is an attribute, which a text cannot have; make it a \
         message, or move the help of an error to `errors.ftl`"
    );
}

#[test]
fn number_is_not_a_key() {
    let error = only_error("a = A\n-NUMBER = 1\n", "a = 가\n");

    assert!(error.contains("`NUMBER` is a function"), "{error}");
}

// The values behind a broken reference are unknown, so a translation that uses one is not wrong.
#[test]
fn a_translation_is_not_blamed_for_a_value_that_a_mistake_hides() {
    let errors = Package::pair(
        "a = { bb }\nb = { $x }\nd = { a }\n",
        "a = { b }\nb = { $x }\nd = { a }\n",
    )
    .errors();

    assert_eq!(
        errors,
        [
            "locales/en/app.ftl:1: `en` has no `bb`; define it in the `en` folder, or write \
             `{ $bb }` for a value"
        ]
    );
}

#[test]
fn a_missing_message_may_be_a_value() {
    for text in ["a = Hello {name}\n", "a = Hello {{name}}\n"] {
        assert_eq!(
            only_error(text, "a = 가\n"),
            "locales/en/app.ftl:1: `en` has no `name`; define it in the `en` folder, or write \
             `{ $name }` for a value"
        );
    }
}
