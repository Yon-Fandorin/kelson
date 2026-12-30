//! What a term call passes and what a term reads of it.

use super::support::{assert_accepted, only_error};

// A term that picks its case, as Fluent writes declensions.
const BRAND: &str = "-brand = { $case ->\n   *[upper] Kelson\n    [lower] kelson\n }\n";

#[test]
fn a_term_shows_only_what_it_is_passed() {
    let error = only_error("a = { -t }\n-t = { $n }\n", "a = 가\n");
    assert!(error.contains("`$n` has no value here"), "{error}");
    let error = only_error("a = { -t }\n-t = { NUMBER($n) }\n", "a = 가\n");
    assert!(error.contains("`$n` has no value here"), "{error}");

    assert_accepted("a = { -t(n: \"x\") }\n-t = { $n }\n", "a = 가\n");
    // An unused term may read any argument.
    assert_accepted("a = A\n-t = { $n }\n", "a = 가\n");

    let error = only_error("a = { -t(\"x\") }\n-t = T\n", "a = 가\n");
    assert!(error.contains("Fluent ignores this argument"), "{error}");

    let error = only_error(
        "a = { -t(n: \"x\") }\n-t = { -u } { $n }\n-u = U\n",
        "a = 가\n",
    );
    assert!(error.contains("cannot be called from a term"), "{error}");
}

// Fluent reads an attribute of a term only in a selector.
#[test]
fn a_term_may_have_attributes() {
    assert_accepted(
        "a = { -x.case ->\n    [y] { -x }\n   *[other] Z\n }\n-x = X\n    .case = y\n",
        "a = 가\n",
    );
    // An attribute may refer to the value of its own term.
    assert_accepted("a = A\n-x = X\n    .c = { -x }\n", "a = 가\n");
    let error = only_error("a = A\n-x = X\n    .c = 1\n    .c = 2\n", "a = 가\n");
    assert!(error.contains("`-x.c` is defined twice"), "{error}");
}

// Fluent takes the default branch when the call passes nothing to choose by.
#[test]
fn a_term_may_choose_by_an_argument_it_is_not_passed() {
    let text = format!("a = About {{ -brand }} and {{ -brand(case: \"lower\") }}\n{BRAND}");
    assert_accepted(&text, "a = 가\n");
    assert_accepted(
        "a = { -t }\n-t = { NUMBER($n) ->\n    [1] K\n   *[other] L\n }\n",
        "a = 가\n",
    );
    // A term that another calls has arguments of its own.
    assert_accepted(
        "a = { -t }\n-u = U\n-v = { $case ->\n   *[x] X\n }\n-t = { -u }{ -v }\n",
        "a = 가\n",
    );
    // A call inside a branch comes after the choice.
    assert_accepted(
        "a = { -t }\n-u = U\n-t = { $case ->\n   *[x] { -u }\n }\n",
        "a = 가\n",
    );
}

// After a term calls another, Fluent looks for its arguments among the values of the text.
#[test]
fn a_term_cannot_choose_by_a_missing_argument_after_a_term_call() {
    let select = "{ $case ->\n   *[x] X\n }";
    for term in [
        format!("-t = {{ -u }} {select}\n"),
        format!("-t = {{ m }} {select}\nm = {{ -u }}\n"),
        format!("-t = {{ -u.a ->\n   *[y] {select}\n }}\n"),
    ] {
        let text = format!("a = {{ -t }}\n-u = U\n    .a = y\n{term}");
        let other = if term.contains("\nm = ") {
            "a = 가\nm = 나\n"
        } else {
            "a = 가\n"
        };

        let error = only_error(&text, other);
        assert!(error.contains("move the select before the call"), "{error}");
    }
}

// What a term reads stays in it, so the caller's arguments are not judged by it.
#[test]
fn an_argument_is_judged_by_the_term_that_gets_it() {
    let text = "a = { -t(n: \"x\") }\n-t = { -u(k: \"v\") }\n-u = { $k ->\n   *[v] V\n }\n";
    assert_eq!(
        only_error(text, "a = 가\n"),
        "locales/en/app.ftl:2: `-u` cannot be called from a term that takes arguments"
    );
}

#[test]
fn an_argument_reaches_a_branch() {
    let call = |arguments: &str| format!("a = {{ -brand({arguments}) }}\n{BRAND}");

    assert_eq!(
        only_error(&call("case: \"lowr\""), "a = 가\n"),
        "locales/en/app.ftl:1: `-brand` has no branch `lowr` for `case`; pass `upper` or `lower`"
    );
    assert_accepted(&call("case: \"upper\""), "a = 가\n");

    let item = "-item = { $count ->\n    [1] item\n   *[other] items\n }\n";
    let error = only_error(
        &format!("a = {{ -item(count: \"1\") }}\n{item}"),
        "a = 가\n",
    );
    assert!(error.ends_with("pass the number, `count: 1`"), "{error}");
    let plural = "-item = { $count ->\n    [one] item\n   *[other] items\n }\n";
    let error = only_error(
        &format!("a = {{ -item(count: \"1\") }}\n{plural}"),
        "a = 가\n",
    );
    assert!(error.ends_with("pass the number, `count: 1`"), "{error}");
    for count in ["1", "5"] {
        assert_accepted(
            &format!("a = {{ -item(count: {count}) }}\n{item}"),
            "a = 가\n",
        );
    }

    // A category names itself as text, too.
    assert_accepted(
        &format!("a = {{ -item(count: \"one\") }}\n{plural}"),
        "a = 가\n",
    );

    let error = only_error(&format!("a = {{ -brand(case: 1) }}\n{BRAND}"), "a = 가\n");
    assert!(error.contains("has no branch `1` for `case`"), "{error}");
    let error = only_error(&format!("a = {{ -item(count: 1.0) }}\n{item}"), "a = 가\n");
    assert!(error.contains("remove the point"), "{error}");
}

#[test]
fn a_branch_in_any_select_of_the_term_is_reached() {
    let term = "-t = { $n ->\n    [a] A\n   *[b] B\n } { $n ->\n    [c] C\n   *[d] D\n }\n";

    assert_accepted(&format!("a = {{ -t(n: \"c\") }}\n{term}"), "a = 가\n");
    // A term that only shows an argument takes any value.
    assert_accepted("a = { -t(n: \"zz\") }\n-t = { $n }\n", "a = 가\n");
}

// Without the check, a misspelled name would leave the default branch in silence.
#[test]
fn a_misspelled_argument_is_refused() {
    assert_eq!(
        only_error(
            &format!("a = {{ -brand(cse: \"lower\") }}\n{BRAND}"),
            "a = 가\n"
        ),
        "locales/en/app.ftl:1: `-brand` does not read `cse`, and it chooses by `case`; correct the \
         name"
    );
    // Fluent ignores an argument of a term that reads none.
    assert_accepted("a = { -t(case: \"lower\") }\n-t = T\n", "a = 가\n");
}

#[test]
fn a_term_gets_no_grouped_number() {
    let term = "-t = { $n ->\n    [1000] K\n   *[other] { $n }\n }\n";
    for value in [
        "NUMBER($x, useGrouping: \"true\")",
        "NUMBER(NUMBER($x, useGrouping: \"true\"))",
    ] {
        let error = only_error(&format!("a = {{ -t(n: {value}) }}\n{term}"), "a = 가\n");
        assert!(error.contains("group it inside `-t`"), "{error}");
    }

    assert_accepted(
        &format!("a = {{ -t(n: NUMBER($x, useGrouping: \"false\")) }}\n{term}"),
        "a = 가\n",
    );
}

// Fluent turns what braces or quotes hold into text, and `NUMBER` hands it on as it is.
#[test]
fn a_term_gets_no_number_as_text() {
    let term = "-t = { $n ->\n    [one] file\n   *[other] files\n }\n";
    for value in ["NUMBER({ $x })", "NUMBER(\"1\")", "NUMBER(NUMBER({ $x }))"] {
        let error = only_error(&format!("a = {{ -t(n: {value}) }}\n{term}"), "a = 가\n");
        assert!(
            error.contains("put the number or variable in it directly"),
            "{value}: {error}"
        );
    }

    assert_accepted(&format!("a = {{ -t(n: NUMBER($x)) }}\n{term}"), "a = 가\n");
    // Without a number branch, text does as well as a number.
    assert_accepted(
        "a = { -t(n: NUMBER({ $x })) }\n-t = { $n ->\n    [y] Y\n   *[other] N\n }\n",
        "a = 가\n",
    );
}

// The advice has to compile once it is followed, so it names a number only if a branch takes it.
#[test]
fn a_number_as_text_is_told_a_number_that_a_branch_takes() {
    let call = |value: &str| {
        format!("a = {{ -t(n: {value}) }}\n-t = {{ $n ->\n    [1] A\n   *[2] B\n }}\n")
    };

    let error = only_error(&call("\"3\""), "a = 가\n");
    assert!(error.contains("pass `1` or `2`"), "{error}");
    let error = only_error(&call("\"2\""), "a = 가\n");
    assert!(error.contains("pass the number, `n: 2`"), "{error}");
    assert_accepted(&call("2"), "a = 가\n");
}

// Fluent reads an attribute as text, also one that looks like a number.
#[test]
fn an_attribute_chooses_no_number_branch() {
    let text = |attribute: &str, keys: &[&str], default: &str| {
        let branches: String = keys.iter().map(|key| format!("    [{key}] 1\n")).collect();

        format!("a = {{ -t.c ->\n{branches}   *[{default}] 2\n }}\n-t = T\n    .c = {attribute}\n")
    };

    for (attribute, keys) in [("1", &["1"]), ("{ 1 }", &["1"]), ("1", &["one"])] {
        let error = only_error(&text(attribute, keys, "other"), "a = 가\n");
        assert!(error.contains("`-t.c` is text"), "{attribute}: {error}");
    }

    assert_accepted(&text("one", &["one"], "other"), "a = 가\n");
    assert_accepted(&text("neuter", &["masculine"], "other"), "a = 가\n");
    assert_accepted(&text("many-files", &["1"], "many-files"), "a = 가\n");
}

// `*[other]` is there for any other text, as a name in a greeting.
#[test]
fn a_term_with_other_as_its_default_takes_any_text() {
    let user = "-user = { $name ->\n    [root] the administrator\n   *[other] user { $name }\n }\n";
    let vendor = "-vendor = { $case ->\n    [gen] Mozilly\n   *[other] Mozilla\n }\n";
    assert_accepted(
        &format!("a = {{ -user(name: \"Ann\") }}\n{user}"),
        "a = 가\n",
    );
    assert_accepted(
        &format!("a = {{ -vendor(case: \"acc\") }}\n{vendor}"),
        "a = 가\n",
    );

    // A named default is one of the cases, so another word is a mistake.
    let brand = "-brand = { $case ->\n    [uppercase] K\n   *[lowercase] k\n }\n";
    let error = only_error(
        &format!("a = {{ -brand(case: \"sentence\") }}\n{brand}"),
        "a = 가\n",
    );
    assert!(
        error.ends_with("pass `uppercase` or `lowercase`"),
        "{error}"
    );
    // Each select that reads the argument needs `*[other]`.
    let both = "-t = { $n ->\n    [a] A\n   *[other] B\n } { $n ->\n    [c] C\n   *[d] D\n }\n";
    let error = only_error(&format!("a = {{ -t(n: \"zz\") }}\n{both}"), "a = 가\n");
    assert!(error.contains("has no branch `zz`"), "{error}");
}

#[test]
fn a_number_falls_to_a_named_default_beside_numbers() {
    let item = "-item = { $n ->\n    [1] one\n    [2] two\n   *[many-files] files\n }\n";
    assert_accepted(&format!("a = {{ -item(n: 5) }}\n{item}"), "a = 가\n");

    // With two names, the number branches are what a number can name.
    let mixed = "-item = { $n ->\n    [1] one\n    [2] two\n   *[x] X\n    [y] Y\n }\n";
    let error = only_error(&format!("a = {{ -item(n: 5) }}\n{mixed}"), "a = 가\n");
    assert!(
        error.ends_with("has no branch `5` for `n`; pass `1` or `2`"),
        "{error}"
    );
}
