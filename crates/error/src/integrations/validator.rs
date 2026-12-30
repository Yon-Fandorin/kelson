//! Turning `validator::ValidationErrors` into field violations. Pointers use the Rust field
//! names validator reports, without the `r#` of raw identifiers.
//!
//! validator reports struct-level (schema) errors under the key `__all__`, so a field with that
//! name cannot be told apart from them and points at the struct. Report such a field with
//! [`Violations`] instead.

use std::error::Error as StdError;

use validator::{ValidationError, ValidationErrors, ValidationErrorsKind};

use super::{
    pointer::escape_token,
    wrapped::{downcast, unwrap_io},
};
use crate::{Args, Violation, Violations};

// The key validator uses for errors of the whole struct.
const WHOLE: &str = "__all__";

// The key validator uses for the indices of a collection it validates directly.
const ITEMS: &str = "_tmp_validator";

// Returns the violations of `ValidationErrors` and their log summary, or `None` for any other
// error. The caller discards the original error because it displays rejected values.
pub fn classify(source: &(dyn StdError + 'static)) -> Option<(Violations, String)> {
    let errors = downcast::<ValidationErrors>(source)?;
    let violations = field_violations(errors);
    let message = log_message(&violations);

    Some((violations, message))
}

// Returns the log summary of a validation failure, or `None` for any other error. A single
// rule is summarized by its code: it has no field pointer, but its parameters can still
// contain rejected values.
pub fn summary(mut source: &(dyn StdError + 'static)) -> Option<String> {
    source = unwrap_io(source);

    // SQLx can repeat the rejected value in each enclosing error's Display.
    #[cfg(feature = "sqlx")]
    while let Some(error) = downcast::<sqlx::Error>(source) {
        source = unwrap_io(error.source()?);
    }

    if let Some(errors) = downcast::<ValidationErrors>(source) {
        return Some(log_message(&field_violations(errors)));
    }

    let rule = downcast::<ValidationError>(source)?;

    Some(format!("validation failed: {}", rule_code(&rule.code)))
}

fn field_violations(errors: &ValidationErrors) -> Violations {
    let mut out = Violations::new();
    collect(errors, "", &mut out);

    out
}

fn collect(errors: &ValidationErrors, prefix: &str, out: &mut Violations) {
    let mut fields: Vec<_> = errors.errors().iter().collect();
    fields.sort_by(|a, b| a.0.cmp(b.0));

    for (field, kind) in fields {
        // Direct collection validation wraps the indices in a synthetic list field.
        let direct_list = field == ITEMS && matches!(kind, ValidationErrorsKind::List(_));
        let pointer = if field == WHOLE || direct_list {
            prefix.to_owned()
        } else {
            let name = field.strip_prefix("r#").unwrap_or(field);

            format!("{prefix}/{}", escape_token(name))
        };

        match kind {
            ValidationErrorsKind::Field(rules) => {
                for rule in rules {
                    out.push(rule_violation(&pointer, rule));
                }
            },
            ValidationErrorsKind::Struct(nested) => collect(nested, &pointer, out),
            ValidationErrorsKind::List(items) => {
                for (index, nested) in items {
                    collect(nested, &format!("{pointer}/{index}"), out);
                }
            },
        }
    }
}

fn rule_violation(pointer: &str, error: &ValidationError) -> Violation {
    // `must_match` stores the other field's value even when the rule code changes.
    let mut params: Vec<_> = error
        .params
        .iter()
        .filter(|(name, _)| !matches!(name.as_ref(), "value" | "other"))
        .collect();
    params.sort_by(|a, b| a.0.cmp(b.0));

    let mut args = Args::new();
    for (name, value) in params {
        args.insert(name.to_string(), value);
    }

    let mut violation = Violation::new(pointer, rule_code(&error.code));
    if let Some(message) = &error.message {
        violation = violation.with_detail(message.to_string());
    }

    violation.with_args(args)
}

// Builds `validation.<rule>` by lowercasing ASCII letters and preserving ASCII digits.
// Other characters become `_`. A segment that does not start with a letter gets an `r` prefix.
fn rule_code(rule: &str) -> String {
    let mut segment: String = rule
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if !segment.starts_with(|c: char| c.is_ascii_lowercase()) {
        segment.insert(0, 'r');
    }

    format!("validation.{segment}")
}

fn log_message(violations: &Violations) -> String {
    let summary: Vec<String> = violations
        .iter()
        .map(|violation| {
            let pointer = if violation.pointer.is_empty() {
                "/"
            } else {
                &violation.pointer
            };

            format!("{pointer} ({})", violation.code)
        })
        .collect();

    format!("validation failed: {}", summary.join(", "))
}
