//! Checks the default branch, key spelling and the order of overlapping branches.

use super::support::{errors, only_error, select};

#[test]
fn a_select_has_a_default_branch() {
    // fluent-syntax takes a bare `*` here, which the walk must not.
    assert_eq!(
        only_error("a = { $x ->\n    [one] 1\n    *}\n", "a = 가\n"),
        "locales/en/app.ftl:1: a select needs a default branch, such as `*[other]`"
    );
}

#[test]
fn a_category_beside_another_name_is_refused() {
    assert_eq!(
        only_error("a = { $x ->\n    [one] 1\n   *[others] 2\n }\n", "a = 가\n"),
        "locales/en/app.ftl:3: `[one]` is a plural category and `[others]` is a name, so `$x` \
         would be text, which no number matches; correct the name, or rename `[one]` if both are \
         names"
    );
    // `other` goes with names, and names that are no category are names.
    let found = errors("en", "a = { $x ->\n    [ones] 1\n   *[others] 2\n }\n");
    assert!(found.is_empty(), "{found:?}");
}

// Fluent takes the first branch that matches, and each number is in `other` or some category.
#[test]
fn a_number_branch_after_other_is_refused() {
    for tag in ["en", "ko", "ru"] {
        assert_eq!(
            errors(tag, "a = { $x ->\n   *[other] 1\n    [0] 2\n }\n"),
            [format!(
                "locales/{tag}/app.ftl:3: `[0]` comes after `[other]`, which may take its number \
                 first; move `[0]` above `[other]`"
            )]
        );
    }

    let found = errors(
        "en",
        "a = { $x ->\n    [other] 1\n    [0] 2\n   *[one] 3\n }\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    // Where `[other]` must be last, one mistake says so.
    for tag in ["he", "qu"] {
        let found = errors(tag, "a = { $x ->\n   *[other] 1\n    [0] 2\n }\n");
        assert_eq!(found.len(), 1, "{tag}: {found:?}");
        assert!(found[0].contains("the last branch"), "{found:?}");
    }
}

#[test]
fn a_key_is_listed_once() {
    for (keys, key) in [
        (&["one", "one"][..], "one"),
        (&["1", "1"], "1"),
        (&["1", "01"], "01"),
        (&["admin", "admin"], "admin"),
    ] {
        assert_eq!(
            errors("en", &select(keys)),
            [format!(
                "locales/en/app.ftl:3: `[{key}]` is listed twice; keep one of them"
            )]
        );
    }
}

// Fluent compares the decimals of two numbers, and the values of texts are whole numbers.
#[test]
fn a_branch_that_no_number_matches_is_refused() {
    assert_eq!(
        only_error("a = { $x ->\n    [1.0] 1\n   *[other] 2\n }\n", "a = 가\n"),
        "locales/en/app.ftl:2: `[1.0]` never matches, since Fluent compares decimals too and the \
         values of texts are whole numbers; remove the point"
    );
}

// A number may fall in a plural category, so number branches go above the categories.
#[test]
fn a_number_branch_after_a_category_is_refused() {
    for (tag, category, number) in [
        ("fr", "one", "0"),
        ("pt", "one", "0"),
        ("en", "one", "1"),
        ("ru", "few", "3"),
        ("pl", "many", "0"),
        ("sl", "two", "2"),
        ("cy", "zero", "0"),
        // The order still matters when the category never matches, as with `one` in Korean.
        ("en", "one", "2"),
        ("ko", "one", "1"),
    ] {
        assert_eq!(
            errors(tag, &select(&[category, number])),
            [format!(
                "locales/{tag}/app.ftl:3: `[{number}]` comes after `[{category}]`, which may take \
                 its number first; move `[{number}]` above `[{category}]`"
            )]
        );
        let found = errors(tag, &select(&[number, category]));
        assert!(found.is_empty(), "{tag}: {found:?}");
    }

    // The first category is the one to move above.
    let found = errors("ru", &select(&["one", "few", "3"]));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with("move `[3]` above `[one]`"), "{found:?}");
}

#[test]
fn a_category_in_another_case_is_refused() {
    for (key, category) in [("One", "one"), ("FEW", "few"), ("Other", "other")] {
        assert_eq!(
            errors("en", &select(&[key])),
            [format!(
                "locales/en/app.ftl:2: `[{key}]` is not the plural category `{category}`, since \
                 Fluent tells the cases apart; write `[{category}]`"
            )]
        );
    }

    // Another spelling may be a name.
    assert!(errors("en", &select(&["ones"])).is_empty());
    // A category or a number beside it is no name, so the case is still a mistake.
    for text in [
        "a = { $x ->\n    [one] 1\n   *[Other] 2\n }\n",
        "a = { $x ->\n    [0] 1\n   *[Other] 2\n }\n",
    ] {
        let found = errors("en", text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("is not the plural category"), "{found:?}");
    }
}

// Beside a name that spells no category, the branches choose by name, which may be in any case.
#[test]
fn a_category_in_another_case_beside_a_name_is_a_name() {
    for text in [
        "a = { $role ->\n    [Admin] 1\n   *[Other] 2\n }\n",
        "a = { $size ->\n    [Few] 1\n   *[Many-Things] 2\n }\n",
        "a = { -t(role: \"Other\") }\n-t = { $role ->\n    [Admin] 1\n   *[Other] 2\n }\n",
    ] {
        let found = errors("en", text);
        assert!(found.is_empty(), "{found:?}");
    }
}

// `[more]` stands for the numbers that are not listed, so no plural rule bears on the select.
#[test]
fn numbers_may_have_a_named_default() {
    for tag in ["en", "ar", "he", "qu"] {
        let found = errors(tag, "a = { $x ->\n    [0] 1\n    [1] 2\n   *[more] 3\n }\n");
        assert!(found.is_empty(), "{tag}: {found:?}");
    }

    // A category as the default still follows the rules of the language.
    let found = errors("ar", "a = { $x ->\n    [1] 1\n   *[few] 2\n }\n");
    assert_eq!(found.len(), 1, "{found:?}");
}
