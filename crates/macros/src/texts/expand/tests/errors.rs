//! The translations of error codes in `errors.ftl`.

use quote::quote;

use super::support::{Package, arguments};

// Returns what is reported of a package whose English and Korean have `errors.ftl` with the given
// text, and no other message.
fn errors_of(english: &str, korean: &str) -> Vec<String> {
    Package::new(&[
        ("locales/en/errors.ftl", english),
        ("locales/ko/errors.ftl", korean),
    ])
    .errors()
}

fn only_problem(english: &str) -> String {
    let errors = errors_of(english, "");
    assert_eq!(errors.len(), 1, "{errors:?}");

    errors.concat()
}

#[test]
fn make_no_variant_and_may_be_missing_from_any_language() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/en/errors.ftl", "order-not_found = Not found\n"),
        ("locales/ko/app.ftl", "a = 가\n"),
        (
            "locales/ko/errors.ftl",
            "order-out_of_stock = 품절 { $item }\n    .help = 나중에\n",
        ),
    ]);

    let analysis = package.analyze(arguments());

    assert!(analysis.errors.is_none());
    assert_eq!(analysis.variants.len(), 1);
    assert_eq!(analysis.languages[0].files.len(), 2);
}

#[test]
fn may_refer_to_a_text_which_then_counts_as_used() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/en/errors.ftl", "order-not_found = { a }\n"),
    ]);

    let analysis = package.analyze(quote!(::kelson_i18n; "locales", ["en"]));

    assert!(analysis.errors.is_none());
    assert!(analysis.variants[0].referenced);
}

#[test]
fn are_listed_with_their_variables_also_through_references() {
    let package = Package::new(&[
        (
            "locales/en/app.ftl",
            "shop = { $shop }\ncart = Cart\n-item = item { $one }\n",
        ),
        (
            "locales/en/errors.ftl",
            "b-code = { shop } { -item(one: \"x\") } { $count }\n    .help = { a-code.help }\n\
             a-code =\n    .help = { $id ->\n        [1] one\n       *[other] more\n    }\n",
        ),
        (
            "locales/ko/app.ftl",
            "shop = { $shop }\ncart = 장바구니\n-item = 물건 { $one }\n",
        ),
    ]);

    let analysis = package.analyze(arguments());

    assert!(analysis.errors.is_none(), "{:?}", package.errors());
    let listed: Vec<_> = analysis.languages[0]
        .errors
        .iter()
        .map(|one| {
            (
                one.key.as_str(),
                one.attribute,
                one.variables.join(","),
                one.place.as_str(),
            )
        })
        .collect();
    let file = "locales/en/errors.ftl";
    assert_eq!(
        listed,
        [
            (
                "a-code",
                Some("help"),
                "id".to_owned(),
                &*format!("{file}:4")
            ),
            (
                "b-code",
                None,
                "count,shop".to_owned(),
                &*format!("{file}:1")
            ),
            (
                "b-code",
                Some("help"),
                "id".to_owned(),
                &*format!("{file}:2")
            ),
        ]
    );
    // Only the default language lists its texts.
    let keys: Vec<_> = analysis.languages[0]
        .checked_texts
        .iter()
        .map(|(key, place)| (key.as_str(), place.as_str()))
        .collect();
    assert_eq!(
        keys,
        [
            ("cart", "locales/en/app.ftl:2"),
            ("shop", "locales/en/app.ftl:1")
        ]
    );
    assert!(analysis.languages[1].checked_texts.is_empty());
}

#[test]
fn are_checked_as_texts_are() {
    for (source, expected) in [
        ("order-empty = {\n", "syntax error in `order-empty`"),
        ("order-empty = { order-empty }\n", "refers to itself"),
        (
            "order-empty = A\n    .help = { order-empty.help }\n",
            "refers to itself",
        ),
        (
            "order-empty = { kelson-typo }\n",
            "`en` has no `kelson-typo`",
        ),
        ("order-empty = { other.help }\n", "`en` has no `other.help`"),
        (
            "order-empty = { DATETIME($n) }\n",
            "`DATETIME` is not a function",
        ),
        (
            "order-empty = { NUMBER($n, minimumFractionDigits: 2) }\n",
            "NUMBER has no option",
        ),
        (
            "order-empty = { $n ->\n    [One] one\n   *[other] more\n }\n",
            "is not the plural category",
        ),
        (
            "-a = { -b } { $name }\n-b = B\norder-empty = { -a(name: \"x\") }\n",
            "cannot be called from a term",
        ),
        (
            "order-empty = A\n    .hint = B\n",
            "`order-empty.hint` is never shown",
        ),
        (
            "kelson-kind-not_found = A\n    .help = B\n",
            "`kelson-kind-not_found.help` is never shown",
        ),
        (
            "kelson-status-404 = A\n    .help = B\n",
            "`kelson-status-404.help` is never shown",
        ),
        (
            "order-empty = A\n    .help = B\n    .help = C\n",
            "`order-empty.help` is defined twice",
        ),
        (
            "order-empty = A\norder-empty = B\n",
            "`order-empty` is already defined",
        ),
    ] {
        let problem = only_problem(source);
        assert!(problem.contains(expected), "{source:?}: {problem}");
    }
}

#[test]
fn are_in_one_namespace_with_the_texts() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "order-empty = A\n"),
        ("locales/en/errors.ftl", "order-empty = B\n"),
        ("locales/ko/app.ftl", "order-empty = 가\n"),
    ]);

    assert_eq!(
        package.errors(),
        [
            "locales/en/errors.ftl:1: `order-empty` is already defined at locales/en/app.ftl:1; \
             keep one of them"
        ]
    );
}

#[test]
fn cannot_refer_to_the_messages_of_kelson() {
    assert_eq!(
        only_problem("order-gone = { kelson-kind-not_found }\n"),
        "locales/en/errors.ftl:1: `en` has no `kelson-kind-not_found`, and a file cannot refer to \
         kelson's own messages; define a term, such as `-missing = ..`, and write `{ -missing }`"
    );
    // The application's own wording of one can be referred to.
    let errors = errors_of(
        "kelson-kind-not_found = Gone\norder-gone = { kelson-kind-not_found }\n",
        "",
    );
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn choose_by_numbers_with_a_fraction() {
    let select =
        |key: &str| format!("order-rate = {{ $rate ->\n    [{key}] some\n   *[other] more\n }}\n");

    for key in ["1.5", "-0.25", "3"] {
        let errors = errors_of(&select(key), "");
        assert!(errors.is_empty(), "{key}: {errors:?}");
    }

    for (key, written) in [("1.0", "1"), ("1.50", "1.5"), ("100.0", "100")] {
        let problem = only_problem(&select(key));
        let expected = format!("`[{key}]` never matches");
        assert!(problem.contains(&expected), "{problem}");
        assert!(
            problem.ends_with(&format!("write `[{written}]`")),
            "{problem}"
        );
    }

    // A file of texts never sees a fraction.
    let package = Package::pair(&select("1.5"), &select("2"));
    let errors = package.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("whole numbers"), "{errors:?}");
}

// French `one` takes `1.5`, so a later branch of that number would never be taken.
#[test]
fn keep_a_fraction_above_the_category_that_takes_it() {
    let french = |text: &str| {
        Package::new(&[("locales/fr/errors.ftl", text)])
            .errors_with(quote!(::kelson_i18n; "locales", ["fr"]))
    };

    let errors =
        french("order-rate = { $rate ->\n    [one] one\n    [1.5] half\n   *[other] more\n }\n");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("move `[1.5]` above `[one]`"),
        "{errors:?}"
    );

    let errors =
        french("order-rate = { $rate ->\n    [1.5] half\n    [one] one\n   *[other] more\n }\n");
    assert!(errors.is_empty(), "{errors:?}");
}

// An argument of an error may have a fraction, so a term may choose by one that the call writes.
#[test]
fn a_term_takes_a_decimal_that_a_branch_writes() {
    let term = "-t = { $n ->\n    [1.5] half\n   *[other] rest\n }\n";
    let found = errors_of(&format!("{term}a = {{ -t(n: 1.5) }}\n"), "");
    assert!(found.is_empty(), "{found:?}");
    // Fluent compares the digits after the point too.
    for value in ["2.5", "1.50"] {
        let problem = only_problem(&format!("{term}a = {{ -t(n: {value}) }}\n"));
        assert!(problem.contains("remove the point"), "{value}: {problem}");
    }
}

#[test]
fn pass_a_fraction_as_text_where_fluent_chooses_otherwise_than_cldr() {
    let package = Package::new(&[(
        "locales/is/errors.ftl",
        "order-rate = { $rate ->\n    [1.5] some\n   *[other] more\n }\n",
    )]);
    let call = quote!(::kelson_i18n; "locales", ["is"]);

    let errors = package.errors_with(call.clone());

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("`[1.5]` never matches in `is`"),
        "{errors:?}"
    );
    assert!(!package.analyze(call).languages[0].decimal_plurals);
}

#[test]
fn a_term_that_nothing_uses_is_checked_too() {
    for text in [
        "-unused = { NUMBER($n, type: \"ordinal\") }\n",
        "-unused = Label\n    .label = { NUMBER($n, type: \"ordinal\") }\n",
    ] {
        let problem = only_problem(text);
        assert!(problem.contains("no option `type`"), "{text:?}: {problem}");
    }
}
