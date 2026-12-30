//! What the languages must share.

use quote::quote;

use super::support::{Package, assert_accepted, only_error};

// Returns what a call with English, Korean and `same_values` reports.
fn same_values_errors(english: &str, korean: &str) -> Vec<String> {
    Package::pair(english, korean)
        .errors_with(quote!(::kelson_i18n; "locales", ["en", "ko"], same_values))
}

#[test]
fn a_complete_language_translates_every_message() {
    assert_eq!(
        only_error("a = A\nb = B\n", "a = 가\n"),
        "locales/en/app.ftl:2: `b` has no `ko` translation; add `b = ..` to a file in the `ko` \
         folder, or list `ko` in `partial`"
    );
}

#[test]
fn a_regional_language_is_complete_too() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/en-GB/app.ftl", "# Nothing yet.\n"),
    ]);

    let errors = package.errors_with(quote!(::kelson_i18n; "locales", ["en", "en-GB"]));

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("`a` has no `en-GB` translation"),
        "{errors:?}"
    );
}

#[test]
fn a_partial_language_may_leave_messages_out() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/ko/app.ftl", "# Nothing yet.\n"),
    ]);

    let errors = package.errors_with(quote!(::kelson_i18n; "locales", ["en"], partial = ["ko"]));

    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_partial_language_has_no_messages_of_its_own() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/ko/app.ftl", "b = 나\n"),
    ]);

    let errors = package.errors_with(quote!(::kelson_i18n; "locales", ["en"], partial = ["ko"]));

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        errors[0],
        "locales/ko/app.ftl:1: `b` is not in `en`, the default language; add it there or remove it"
    );
}

#[test]
fn a_translation_cannot_add_messages() {
    assert_eq!(
        only_error("a = A\n", "a = 가\nb = 나\n"),
        "locales/ko/app.ftl:2: `b` is not in `en`, the default language; add it there or remove it"
    );
}

#[test]
fn a_translation_cannot_add_values() {
    assert_eq!(
        only_error(
            "greeting = Hello { $name }.\n",
            "greeting =\n    안녕 { $who }.\n"
        ),
        "locales/ko/app.ftl:2: `greeting` uses `$who`, which `en` does not have; `en` has `$name`"
    );
    assert!(only_error("a = A\n", "a = { $x }\n").ends_with("`en` has no values"));
}

#[test]
fn a_translation_may_use_fewer_values() {
    assert_accepted("greeting = Hello { $name }.\n", "greeting = 안녕하세요.\n");
}

#[test]
fn with_same_values_a_translation_leaves_no_value_out() {
    let errors = same_values_errors(
        "greeting = Hello { $name } ({ $id }).\nbye = Bye\n",
        "# 인사.\n\ngreeting = 안녕 { $who }.\n",
    );

    assert_eq!(
        errors,
        [
            "locales/ko/app.ftl:3: `greeting` uses `$who`, which `en` does not have; `en` has \
             `$id`, `$name`",
            "locales/ko/app.ftl:3: `greeting` leaves out `$id`, which `en` has; use it, or remove \
             `same_values` from `texts!`",
            "locales/ko/app.ftl:3: `greeting` leaves out `$name`, which `en` has; use it, or remove \
             `same_values` from `texts!`",
            "locales/en/app.ftl:2: `bye` has no `ko` translation; add `bye = ..` to a file in the \
             `ko` folder, or list `ko` in `partial`",
        ]
    );
}

#[test]
fn with_same_values_choosing_and_referring_use_a_value() {
    let shown = "a = { $role }\n";
    let chooses = "a = { $role ->\n    [admin] A\n   *[other] B\n }\n";
    for (english, korean) in [
        (shown, chooses),
        (chooses, shown),
        ("a = { b }\nb = { $x }\n", "a = { $x }\nb = { $x }\n"),
        ("a = { $x }\nb = { $x }\n", "a = { b }\nb = { $x }\n"),
        ("a = { $x }\n", "a = { -t(n: NUMBER($x)) }\n-t = { $n }\n"),
        ("a = { $id }\n", "a = { -t(x: NUMBER($id)) }\n-t = T\n"),
    ] {
        let errors = same_values_errors(english, korean);
        assert!(errors.is_empty(), "{english}{korean}{errors:?}");
    }

    for (english, korean, left_out) in [
        (chooses, "a = 가\n", &["`a` leaves out `$role`"][..]),
        (
            "a = { b }\nb = { $x }\n",
            "a = { b }\nb = 나\n",
            &["`a` leaves out `$x`", "`b` leaves out `$x`"],
        ),
        (
            "a = { -t(n: NUMBER($x)) }\n-t = { $n }\n",
            "a = 가\n",
            &["`a` leaves out `$x`"],
        ),
    ] {
        let errors = same_values_errors(english, korean);
        assert_eq!(errors.len(), left_out.len(), "{errors:?}");
        for (error, expected) in errors.iter().zip(left_out) {
            assert!(error.contains(expected), "{errors:?}");
        }
    }
}

// A mistake can hide values, which the translation then only seems to leave out.
#[test]
fn with_same_values_a_mistake_is_not_reported_as_a_left_out_value() {
    let errors = same_values_errors("a = { $x }\n", "a = { b }\n");

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("`ko` has no `b`"), "{errors:?}");
}

#[test]
fn with_same_values_a_partial_language_is_checked_for_what_it_translates() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = { $x }\nb = { $y }\n"),
        ("locales/ko/app.ftl", "a = 가\n"),
    ]);

    for args in [
        quote!(::kelson_i18n; "locales", ["en"], partial = ["ko"], same_values),
        quote!(::kelson_i18n; "locales", ["en"], same_values, partial = ["ko"],),
    ] {
        assert_eq!(
            package.errors_with(args),
            [
                "locales/ko/app.ftl:1: `a` leaves out `$x`, which `en` has; use it, or remove \
                 `same_values` from `texts!`"
            ]
        );
    }
}

#[test]
fn same_values_does_not_check_errors_ftl() {
    let package = Package::new(&[
        (
            "locales/en/errors.ftl",
            "order-not_found = { $id }\n    .help = { $id }\n",
        ),
        (
            "locales/ko/errors.ftl",
            "order-not_found = 없음\n    .help = 확인\n",
        ),
    ]);

    let errors = package.errors_with(quote!(::kelson_i18n; "locales", ["en", "ko"], same_values));

    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_translation_adds_no_value_through_a_reference() {
    let errors = Package::pair("a = { b }\nb = B\n", "a = { b }\nb = { $name }\n").errors();

    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("`a` uses `$name`"), "{errors:?}");
    assert!(errors[1].contains("`b` uses `$name`"), "{errors:?}");
}

#[test]
fn a_syntax_error_is_not_repeated_as_missing_translations() {
    let error = only_error("a = A\nb = B\n", "a = 가\nb = {\n");

    assert!(error.starts_with("locales/ko/app.ftl:"), "{error}");
    assert!(!error.contains("translation"), "{error}");
}
