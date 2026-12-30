//! The branches that a language may choose by plural category.

use super::support::{Package, arguments, errors, select};

#[test]
fn a_language_chooses_by_the_categories_that_were_checked() {
    for (tag, keys) in [
        ("en", &["one", "two", "few", "many"][..]),
        ("en-GB", &["one"]),
        ("ko", &["one"]),
        ("ru", &["one", "few", "many"]),
        ("pl", &["one", "few", "many"]),
        ("cs", &["one", "few", "many"]),
        ("zh-Hant-TW", &["one"]),
        ("cy", &["zero", "one", "two", "few", "many"]),
        ("ar", &["zero", "one", "two"]),
        ("lv", &["one"]),
        ("fr", &["one"]),
        ("pt-BR", &["one"]),
        ("pt-PT", &["one"]),
        ("he", &["one", "two"]),
        ("ca-valencia", &["one"]),
        ("fil", &["one"]),
    ] {
        let found = errors(tag, &select(keys));
        assert!(found.is_empty(), "{tag}: {found:?}");
    }
}

#[test]
fn a_category_whose_rule_differs_from_cldr_is_refused() {
    for (tag, key) in [
        ("ar-EG", "few"),
        ("es-419", "many"),
        ("kw", "two"),
        ("pt-PT", "many"),
    ] {
        assert_eq!(
            errors(tag, &select(&[key])),
            [format!(
                "locales/{tag}/app.ftl:2: choose by numbers, such as `[1]`, and `*[other]` in \
                 place of `[{key}]`, which Fluent chooses otherwise than CLDR in `{tag}`"
            )]
        );
    }
}

#[test]
fn a_language_that_was_not_checked_chooses_by_numbers_only() {
    // The library has no rules for `qu` and `cv`, reads `en` but not `eng`, and gives the variant
    // of Portuguese in Portugal the rules of the language.
    for tag in ["qu", "cv", "eng", "und", "pt-PT-valencia"] {
        assert_eq!(
            errors(tag, &select(&["one"])),
            [format!(
                "locales/{tag}/app.ftl:2: kelson has not checked the plural rules of `{tag}`; \
                 choose by numbers, such as `[1]`, and `*[other]`"
            )]
        );
        let found = errors(tag, &select(&["0", "1"]));
        assert!(found.is_empty(), "{tag}: {found:?}");
    }
}

// Where the rules differ from CLDR, a number may fall in `other` for the library alone. Only the
// default branch, listed last, gives the same text either way.
#[test]
fn other_is_the_last_default_where_the_rules_differ() {
    let refused = |text: &str| {
        let errors = errors("he", text);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].ends_with(
                "make `[other]` the default and the last branch, `*[other]`: Fluent's plural \
                 rules for `he` differ from CLDR's"
            ),
            "{errors:?}"
        );
    };

    refused("a = { $x ->\n    [other] 1\n   *[two] 2\n }\n");
    refused("a = { $x ->\n   *[other] 1\n    [20] 2\n }\n");
    // A language that was not checked may differ in any category.
    let found = errors("qu", "a = { $x ->\n    [other] 1\n   *[1] 2\n }\n");
    assert_eq!(
        found,
        [
            "locales/qu/app.ftl:2: kelson has not checked the plural rules of `qu`, so make `[other]` \
          the default and the last branch, `*[other]`"
        ]
    );
    // Names choose no number.
    let found = errors("qu", "a = { $x ->\n    [other] 1\n   *[admin] 2\n }\n");
    assert!(found.is_empty(), "{found:?}");
    // Without `other`, or in a language whose rules match, the order is free.
    assert!(errors("he", "a = { $x ->\n    [one] 1\n   *[two] 2\n }\n").is_empty());
    assert!(errors("en", "a = { $x ->\n    [other] 1\n   *[one] 2\n }\n").is_empty());
}

#[test]
fn a_category_that_a_language_lacks_is_accepted_except_zero() {
    for tag in ["en", "ko", "fr", "pt-BR", "he"] {
        assert_eq!(
            errors(tag, &select(&["zero"])),
            [format!(
                "locales/{tag}/app.ftl:2: `{tag}` has no plural category `zero`, so `[zero]` \
                 never matches; write `[0]`"
            )]
        );
    }
}

// A string is matched by its name, not by the plural rules of the language.
#[test]
fn a_select_on_a_string_has_no_plural_rules() {
    let attribute =
        "a = { -x.gender ->\n    [few] 1\n   *[other] 2\n }\n-x = X\n    .gender = few\n";
    let passed = "a = { -t(n: \"few\") }\n-t = { $n ->\n    [few] 1\n   *[other] 2\n }\n";

    for text in [attribute, passed] {
        let found = errors("ar", text);
        assert!(found.is_empty(), "{found:?}");
    }
}

#[test]
fn a_number_reaches_the_plural_rules_through_a_term() {
    let found = errors(
        "ar",
        "a = { -t(n: 3) }\n-t = { $n ->\n    [few] 1\n   *[other] 2\n }\n",
    );

    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("locales/ar/app.ftl:3: "), "{found:?}");
}

// A rule that no message needs would only make the program larger.
#[test]
fn a_rule_is_written_only_where_a_value_may_choose_by_category() {
    let rules = |english: &str, korean: &str| {
        let code = Package::pair(english, korean).code(arguments());

        code.matches("Operands :: new").count()
    };

    let by_category = select(&["one"]);

    // Every number is `other` in Korean.
    assert_eq!(rules(&by_category, &by_category), 1);
    let by_number = select(&["1"]);
    assert_eq!(rules(&by_number, &by_number), 0);
    // The files decide this one.
    let decided = "a = { 1 ->\n    [one] 1\n   *[other] 2\n }\n";
    assert_eq!(rules(decided, decided), 0);
}
