//! Checks variable references, defaults, nesting and invalid syntax.

use kelson_config::{Config, Diagnostic};

use crate::{
    fixtures::Text,
    support::{MARKER, assert_redacted},
};

const FILE_AS_VARIABLE: &str = "file names a file reference; expected ${file:path}";

const FILE_DEFAULT: &str = "a file reference takes no default or message";

// Loads `text` as `section.value` with the given variables.
fn expand(text: &str, variables: &[(&str, &str)]) -> Result<String, Diagnostic> {
    let settings = Config::new()
        .without_files()
        .environment(variables.iter().copied())
        .override_value("section.value", text)
        .load()?;

    Ok(settings.section::<Text>("section")?.value.value)
}

#[expect(clippy::panic, reason = "a helper that only the tests call")]
#[track_caller]
fn assert_rejected(text: &str, variables: &[(&str, &str)], reason: &str) -> Diagnostic {
    let Err(error) = expand(text, variables) else {
        panic!("{text:?} was accepted");
    };

    assert_eq!(error.origin, "overrides", "{text}");
    assert_eq!(error.key, "section.value", "{text}");
    assert_eq!(error.reason, reason, "{text}");

    error
}

#[test]
fn a_default_replaces_a_missing_or_empty_variable() {
    for (text, variables, expected) in [
        ("${HOST:-localhost}", &[][..], "localhost"),
        ("${HOST:-localhost}", &[("HOST", "")], "localhost"),
        ("${HOST:-localhost}", &[("HOST", "db")], "db"),
        ("${HOST:-}", &[], ""),
        ("${HOST}", &[("HOST", "")], ""),
        (
            "postgres://${USER:-app}@${HOST:-localhost}/${NAME}",
            &[("NAME", "shop"), ("USER", "")],
            "postgres://app@localhost/shop",
        ),
        // The default follows the `$` rules of the rest of the string.
        ("${HOST:-a$b$${c}}", &[], "a$b${c}"),
        ("${HOST:-$$${PORT}}", &[("PORT", "1")], "$1"),
        ("${HOST:-:- :? }", &[], ":- :? "),
    ] {
        assert_eq!(expand(text, variables).unwrap(), expected, "{text}");
    }
}

#[test]
fn defaults_hold_references_and_paired_braces() {
    let fallback = "${PRIMARY:-${SECONDARY:-none}}";
    for (text, variables, expected) in [
        (fallback, &[][..], "none"),
        (fallback, &[("SECONDARY", "b")], "b"),
        (fallback, &[("PRIMARY", "a"), ("SECONDARY", "b")], "a"),
        ("${A:-<${B}>}", &[("B", "b")], "<b>"),
        // Braces pair up, so these defaults end at the last brace of the string.
        (r#"${A:-{"k":{}}}"#, &[], r#"{"k":{}}"#),
        (r#"${A:-{"k":{}}}"#, &[("A", "set")], "set"),
        ("${A:-{}}!", &[("A", "set")], "set!"),
        ("${A:-$${B}}", &[], "${B}"),
        ("${A:-$${B}}", &[("A", "set")], "set"),
        // A lone `}` closes the reference, and the rest is ordinary text.
        ("${A:-a}b}", &[], "ab}"),
        ("${A:-a}b}", &[("A", "set")], "setb}"),
        // Replacement text is not read again, even from inside a default.
        ("${A:-${B}}", &[("B", "${C}")], "${C}"),
    ] {
        assert_eq!(expand(text, variables).unwrap(), expected, "{text}");
    }

    for text in ["${A:-{}", "${A:-${B}", "${A:-$${}"] {
        assert_rejected(text, &[("A", "set")], "unterminated reference");
    }
}

#[test]
fn an_unused_default_reads_nothing_but_keeps_its_syntax_rules() {
    let set = [("A", "set")];
    for text in [
        "${A:-${UNSET}}",
        "${A:-${UNSET:?required}}",
        "${A:-${file:missing}}",
        "${A:-${B:-${UNSET}}}",
        "${A:-${file:${UNSET}}}",
    ] {
        assert_eq!(expand(text, &set).unwrap(), "set", "{text}");
    }

    for (text, reason) in [
        (
            "${A:-${B-x}}",
            "unsupported reference operator; expected :- or :?",
        ),
        ("${A:-${}}", "invalid variable name"),
        ("${A:-${B:-${file:}}}", "empty file path"),
        ("${A:-${file}}", FILE_AS_VARIABLE),
        ("${A:-${file:db:-x}}", FILE_DEFAULT),
    ] {
        assert_rejected(text, &set, reason);
    }
}

#[test]
fn references_nest_up_to_32_deep() {
    let nested = |depth: usize| {
        let opening = "${A:-".repeat(depth);
        let closing = "}".repeat(depth);

        format!("{opening}bottom{closing}")
    };

    assert_eq!(expand(&nested(32), &[]).unwrap(), "bottom");
    for variables in [&[][..], &[("A", "set")]] {
        assert_rejected(&nested(33), variables, "references nested too deeply");
    }

    // File paths count toward the same limit.
    let paths = format!("{}x{}", "${file:".repeat(33), "}".repeat(33));
    assert_rejected(&paths, &[], "references nested too deeply");

    // References side by side do not add depth.
    assert_eq!(
        expand(&"${A:-x}".repeat(100), &[]).unwrap(),
        "x".repeat(100)
    );
}

#[test]
fn a_required_variable_reports_its_message() {
    let text = "${DB_PASSWORD:?set DB_PASSWORD in the deployment}";
    for variables in [&[][..], &[("DB_PASSWORD", "")]] {
        let error = assert_rejected(
            text,
            variables,
            "required environment variable is missing or empty",
        );
        assert_eq!(
            error.message.as_deref(),
            Some("set DB_PASSWORD in the deployment")
        );
        assert_eq!(
            error.to_string(),
            "overrides (section.value): required environment variable is missing or empty: \
             set DB_PASSWORD in the deployment"
        );
    }

    assert_eq!(
        expand(text, &[("DB_PASSWORD", "secret")]).unwrap(),
        "secret"
    );

    let error = assert_rejected(
        "a-${NAME:?}-b",
        &[],
        "required environment variable is missing or empty",
    );
    assert_eq!(error.message, None);
    assert_eq!(
        error.to_string(),
        "overrides (section.value): required environment variable is missing or empty"
    );

    // A required variable inside a default is checked when the default is used.
    let fallback = "${A:-${B:?set A or B}}";
    assert_eq!(expand(fallback, &[("B", "b")]).unwrap(), "b");
    let error = assert_rejected(
        fallback,
        &[],
        "required environment variable is missing or empty",
    );
    assert_eq!(error.message.as_deref(), Some("set A or B"));

    // Other failures carry no message.
    let error = assert_rejected("${UNSET}", &[], "missing environment variable");
    assert_eq!(error.message, None);
}

#[test]
fn a_required_message_stays_literal_text_on_one_line() {
    let reason = "required environment variable is missing or empty";
    for (text, message) in [
        ("${A:?pay $5 to $$ {now}}", "pay $5 to $$ {now}"),
        ("${A:?write $${A} here}", "write ${A} here"),
        ("${A:?a: b:-c:?d}", "a: b:-c:?d"),
        ("${A:?one\ntwo\r\n\tthree}", r"one\ntwo\r\n\tthree"),
        ("${A:?\u{1b}[31mred\u{0}}", r"\u{1b}[31mred\u{0}"),
        ("${A:?x\u{2028}y\u{2029}z}", r"x\u{2028}y\u{2029}z"),
        (
            "${A:?배포 설정에 넣으세요 \"A\" C:\\x}",
            "배포 설정에 넣으세요 \"A\" C:\\x",
        ),
    ] {
        let error = assert_rejected(text, &[], reason);
        assert_eq!(error.message.as_deref(), Some(message), "{text:?}");
        assert_eq!(error.to_string().lines().count(), 1, "{text:?}");
    }

    // The message never expands, so a secret cannot reach the error through it.
    for text in [
        "${A:?was ${TOKEN}}",
        "${A:?${TOKEN:-x}}",
        "${A:?${file:token}}",
    ] {
        for variables in [&[("TOKEN", MARKER)][..], &[("A", "set"), ("TOKEN", MARKER)]] {
            let error = assert_rejected(
                text,
                variables,
                "references are not supported in a :? message",
            );
            assert_eq!(error.message, None);
            assert_redacted(&error);
        }
    }
}

#[test]
fn other_forms_are_rejected_with_what_is_wrong() {
    const OPERATOR: &str = "unsupported reference operator; expected :- or :?";
    const FORM: &str =
        "unknown reference; expected ${NAME}, ${NAME:-default}, ${NAME:?message} or ${file:path}";
    const NAME: &str = "invalid variable name";

    for (text, reason) in [
        ("${A-x}", OPERATOR),
        ("${A?x}", OPERATOR),
        ("${A+x}", OPERATOR),
        ("${A=x}", OPERATOR),
        ("${A:+x}", OPERATOR),
        ("${A:=x}", OPERATOR),
        ("${env:A}", FORM),
        ("${other:x}", FORM),
        ("${File:x}", FORM),
        ("${A:x}", FORM),
        ("${A:}", FORM),
        ("${}", NAME),
        ("${:-x}", NAME),
        ("${:?x}", NAME),
        ("${-x}", NAME),
        ("${A.B}", NAME),
        ("${A }", NAME),
        ("${ file:x}", NAME),
        ("${a{b}}", NAME),
        ("${file:}", "empty file path"),
        ("${file:${EMPTY}}", "empty file path"),
        ("${two words}", NAME),
        ("${", "unterminated reference"),
        ("${A", "unterminated reference"),
    ] {
        let variables = [("A", MARKER), ("EMPTY", "")];
        let error = assert_rejected(text, &variables, reason);
        assert_redacted(&error);
    }
}

// A slip such as `${file:-path}` must not turn the path into the value.
#[test]
fn file_is_not_a_variable_name() {
    for text in [
        "${file}",
        "${file:-x}",
        "${file:-/run/secrets/db}",
        "${file:?x}",
        "${file-x}",
    ] {
        for variables in [&[][..], &[("file", MARKER)]] {
            let error = assert_rejected(text, variables, FILE_AS_VARIABLE);
            assert_eq!(error.message, None, "{text}");
            assert_redacted(&error);
        }
    }
}
