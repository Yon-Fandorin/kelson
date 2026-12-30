//! Files written by hand, each for one part of what a message can hold.

use kelson_i18n::Value;

use super::{both::Both, samples::samples};

// Asserts that the files of the language `tag` show what Fluent shows, with each sample in every
// variable of `variables`.
fn assert_same(tag: &'static str, app: &str, errors: &str, variables: &[&str]) {
    let both = Both::new(tag, app, errors).unwrap_or_else(|errors| panic!("{errors:?}"));
    assert_samples(&both, variables);
}

fn assert_samples(both: &Both, variables: &[&str]) {
    let mut compared = 0;
    for sample in samples() {
        let values: Vec<(&str, Value<'_>)> = variables
            .iter()
            .map(|&variable| (variable, sample.clone()))
            .collect();
        compared += both.assert_same(&values);
    }

    assert!(compared > 0);
}

#[test]
fn text_and_values() {
    let app = r#"plain = Plain text.
value = Hello { $s }, { $s }!
lines =
    One { $s }
      two

    four
literals = { 5 } { -1234567 } { 007 } { 1.50 } { "text" } { "" }
empty = { "" }
braced = { { { $s } } }
"#;

    assert_same(
        "en",
        app,
        "e = { $s } { value }\n    .help = { lines }\n",
        &["s"],
    );
}

// Marks of the compiled form are control characters, which a text may hold too.
#[test]
fn control_and_special_characters() {
    let app = "raw = a\u{1}b\u{2}c\u{3}d\u{4}e\u{5}f\u{6}g\u{7}h\u{8}i\ttab\n\
               escaped = { \"\\u0000\\u0001\\u0002\\u0003\\u0004\\u0005\\u0006\\u0007\\u0008\" }\
               { \"{}\\\\\\\"\" }{ \"\\U01F600\" }\n\
               chosen = { $n ->\n    [1] { \"\\u0004\\u0005\" }\n   *[other] \u{5}{ $s }\u{4}\n }\n\
               among = { raw }|{ escaped }|{ $s }\n";

    assert_same("en", app, "e = { among } { chosen }\n", &["n", "s"]);
}

#[test]
fn a_file_with_a_byte_order_mark_and_crlf() {
    let app = "\u{feff}greeting = Hi\r\nlines =\r\n    One\r\n    Two { $s }\r\n";

    assert_same("en", app, "", &["s"]);
}

#[test]
fn selects_by_number_and_category() {
    let app = r"a = { $n ->
    [0] none
    [1] single
    [one] one { $n }
   *[other] { $n } more
 }
default-first = { $n ->
   *[1] first
    [2] two
    [one] category
 }
category-default = { $n ->
    [0] zero
   *[one] one
    [two] two
 }
named-rest = { $n ->
    [1] one
    [2] two
   *[more] more
 }
only = { $n ->
   *[other] always { $s }
 }
literal = { 1 ->
    [one] one
   *[other] { $s }
 }
literal-number = { 2 ->
    [2] two { $s }
   *[other] other
 }
zero = { -0 ->
    [0] zero
   *[other] other
 }
zero-key = { $n ->
    [-0] zero
   *[other] other
 }
";

    let errors = r"e = { $n ->
    [1.5] half
    [0] zero
    [one] one
   *[other] { a }
 }
f = { NUMBER($n) ->
    [one] one
   *[other] { $n }
 }
";

    for tag in [
        "en", "ko", "ru", "cy", "lv", "pt", "pt-PT", "fil", "gd", "he",
    ] {
        // Where the categories differ from Fluent, keep to those that it may use.
        let errors = match tag {
            "lv" | "he" => errors.replace("[1.5] half\n    ", ""),
            _ => errors.to_owned(),
        };

        assert_same(tag, app, &errors, &["n", "s"]);
    }
}

// The default takes its number before a later branch can, as in the order of the file. Beside a
// name, a number may follow `[other]`.
#[test]
fn other_as_the_default_takes_its_number_before_a_later_branch() {
    let select = "{ $n ->\n   *[other] A\n    [5] B\n    [x] C\n }\n";

    assert_same("pt", "", &format!("e = {select}"), &["n"]);
    let term = format!("-t = {select}m = {{ -t(n: NUMBER($n)) }}\n");
    assert_same("pt", &term, "", &["n"]);
}

#[test]
fn selects_by_name() {
    let app = r#"a = { $s ->
    [male] he
    [female] she { $s }
   *[other] they
 }
default-first = { $s ->
   *[male] he
    [female] she
 }
literal = { "female" ->
    [female] she { $s }
   *[male] he
 }
digits = { "1" ->
    [male] he
   *[female] she
 }
"#;

    let errors = r"e = { $s ->
    [male] he
    [female] she
   *[x] x
 }
";

    for tag in ["en", "ar", "lt"] {
        assert_same(tag, app, errors, &["n", "s"]);
    }
}

#[test]
fn nested_selects_and_references() {
    let app = r"count = { $n ->
    [one] one item
   *[other] { $n } items
 }
who = { $s ->
    [male] his
   *[female] her
 }
cart = { who } cart: { $n ->
    [0] empty
    [one] { who } { count }
   *[other] { $m ->
        [one] { count }, one
       *[other] { count } { $m }
    }
 }
twice = { cart } / { cart }
";

    let errors = r"e = { cart }
    .help = { e2.help } { count }
e2 = x
    .help = { $m ->
        [1] one
       *[other] { who }
    }
";

    for tag in ["en", "ru", "gd"] {
        assert_same(tag, app, errors, &["n", "m", "s"]);
    }
}

#[test]
fn terms_and_their_arguments() {
    let app = r#"-brand = Kelson
    .gender = neuter
-cased = { $case ->
   *[other] item { $count }
    [dative] to item { $count ->
        [one] one
       *[other] { $count }
    }
 }
-wrap = [{ -brand }]
-number = { NUMBER($value, useGrouping: "true") } ({ $value })
plain = { -brand } { -wrap } { -brand() }
attribute = { -brand.gender ->
    [neuter] it { $s }
   *[other] they
 }
literal = { -cased(case: "dative", count: 1) } { -cased(case: "x", count: 5) }
passed = { -cased(case: "dative", count: NUMBER($n)) }
grouped = { -number(value: NUMBER($n)) } { -number(value: 1234567) } { -number(value: "7654321") } { -number(value: "1234.5") }
-number-of = { NUMBER($value, useGrouping: "true") }
referred = { -number-of(value: plain) } { -number-of(value: digits) } { -number-of(value: long) }
digits = 1234567
long = { $s }
-form = { $case ->
    [dative] to it
   *[other] it
 }
-count = { NUMBER($value) ->
    [1] one
   *[other] many
 }
unpassed = { -form } { -form() } { -count }
"#;

    for tag in ["en", "ko"] {
        assert_same(
            tag,
            app,
            "e = { passed } { grouped } { referred }\n",
            &["n", "s"],
        );
    }
}

#[test]
fn a_term_that_chooses_by_name_keeps_leading_zeros() {
    let app = "-user = { $name ->\n    [root] the administrator\n   *[other] user { $name }\n }\n\
               greeting = { -user(name: \"007\") }\n";
    let both = Both::new("en", app, "").unwrap();

    assert_eq!(both.text("greeting", &[]), "user 007");
    both.assert_same(&[]);
}

// A term attribute that shows an argument chooses by what it spells.
#[test]
fn a_term_attribute_that_chooses_by_an_argument() {
    let app = "-t = T\n    .kind = { $k }\n\
               a = { -t.kind(k: NUMBER($n)) ->\n    [1] one\n    [male] he\n   *[other] { $n }\n }\n\
               -u = U\n    .kind = x{ $k }\n\
               b = { -u.kind(k: NUMBER($n)) ->\n    [x1] one\n   *[other] { $n }\n }\n";

    assert_same("en", app, "e = { a } { b }\n", &["n"]);
}

// Braces make text of an argument, which `NUMBER` groups only if it is digits alone. A value of a
// text keeps its name through them, which must not change what an error shows.
#[test]
fn number_around_braces_takes_an_argument_of_an_error_as_text() {
    let errors = "x = { NUMBER({ $n }, useGrouping: \"true\") }\n";

    assert_same("en", "", errors, &["n"]);
}

// `$t` reaches `NUMBER` through a reference. The parts of a text need its name, which must not
// change what the text shows.
#[test]
fn number_around_a_reference_groups_a_string_as_fluent_does() {
    let app = "a = { NUMBER(b, useGrouping: \"true\") }\nb = { $t }\n";

    assert_same("en", app, "", &["t"]);
}

// A selector sees the plain number, so Fluent reads a file in which it does not group.
#[test]
fn number_groups_what_is_shown_and_not_what_chooses() {
    let written = |selector: &str| {
        format!(
            "a = {{ NUMBER($n, useGrouping: \"{selector}\") ->\n    [1000] K {{ NUMBER($n, \
             useGrouping: \"true\") }}\n    [one] one\n   *[other] {{ NUMBER($n, useGrouping: \
             \"true\") }}\n }}\n\
             b = {{ NUMBER($s, useGrouping: \"false\") }} {{ NUMBER($s) }} {{ NUMBER($n) }}\n\
             c = {{ NUMBER(1234567, useGrouping: \"true\") }} {{ NUMBER(123, useGrouping: \
             \"true\") }} {{ NUMBER(-1234567.50, useGrouping: \"true\") }} {{ NUMBER(\"+12345\", \
             useGrouping: \"true\") }} {{ NUMBER(\"1234.5\", useGrouping: \"true\") }}\n\
             d = {{ NUMBER(b, useGrouping: \"true\") }} {{ NUMBER({{ $n }}, useGrouping: \
             \"true\") }}\n\
             e = {{ NUMBER(NUMBER($n, useGrouping: \"{selector}\")) ->\n    [one] one\n   \
             *[other] {{ $n }}\n }}\n"
        )
    };

    let errors =
        "x = { NUMBER($n, useGrouping: \"true\") } { NUMBER($s, useGrouping: \"true\") }\n";

    for tag in ["en", "ko", "cy", "fil"] {
        let both = Both::against(tag, [&written("true"), errors], [&written("false"), errors])
            .unwrap_or_else(|errors| panic!("{errors:?}"));
        assert_samples(&both, &["n", "s"]);
    }
}

#[test]
fn errors_take_arguments_of_any_kind() {
    let errors = "plain = Gone\nshown = { $x } { $y }\n    .help = Try { $y }.\n\
                  chosen = { $x ->\n    [0] zero\n    [1.5] half\n    [one] one { $x }\n    \
                  [few] few { $x }\n    [many] many { $x }\n   *[other] other { $x }\n }\n\
                  named = { $x ->\n    [male] he\n    [1000] K\n   *[female] { $x }\n }\n";

    // Fluent chooses some of the categories here otherwise in `ar`, `lt` and `he`.
    for tag in [
        "en", "ru", "cy", "fil", "gd", "gv", "hi", "am", "pt", "pt-PT", "en-GB",
    ] {
        let errors = match tag {
            "pt" | "pt-PT" => errors.replace("    [many] many { $x }\n", ""),
            _ => errors.to_owned(),
        };

        assert_same(tag, "", &errors, &["x", "y"]);
    }
}

// Asserts that the message `e` of `errors` shows `expected` with `args`, compiled and in Fluent.
fn assert_error(errors: &str, args: &[(&str, Value<'_>)], expected: &str) {
    let both = Both::new("en", "", errors).unwrap_or_else(|errors| panic!("{errors:?}"));

    assert_eq!(both.error("e", None, args).as_deref(), Some(expected));
    assert_eq!(
        both.reference.message("e", None, args).as_deref(),
        Some(expected)
    );
}

// Only the branch that is chosen is read.
#[test]
fn an_argument_that_only_another_branch_needs_may_be_missing() {
    let errors = "e = { $m ->\n    [a] { $x } { $y ->\n       *[other] y\n     }\n   *[b] b\n }\n";

    assert_error(errors, &[("m", Value::Text("b".into()))], "b");
}

// The arguments are a map to Fluent.
#[test]
fn the_last_argument_of_a_name_counts() {
    let args = [("n", Value::Integer(1)), ("n", Value::Integer(2))];

    assert_error("e = { $n }\n", &args, "2");
}
