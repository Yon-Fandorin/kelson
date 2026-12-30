//! The values that a term call passes by name. Fluent ignores those that the term does not read
//! and takes the default branch for those that match none, both without an error.

use std::collections::BTreeMap;

use fluent_syntax::{
    ast::{InlineExpression, NamedArgument, Variant, VariantKey},
    unicode::unescape_unicode_to_string,
};

use crate::texts::{branches, function, number::Number};

// The arguments that a term reads, each with the branches of the selects that choose by it. One
// that the term only shows has none.
pub type Reads<'a> = BTreeMap<&'a str, Vec<&'a [Variant<&'a str>]>>;

// Returns what is wrong with the values that a call of `-term` passes, each with the part of the
// file at fault.
pub fn check<'a>(
    term: &str,
    named: &[NamedArgument<&'a str>],
    reads: &Reads<'a>,
) -> Vec<(&'a str, String)> {
    let passed = |read: &str| named.iter().any(|argument| argument.name.name == read);
    // A misspelled argument name can leave a selector without a value.
    let open = reads
        .iter()
        .find(|(read, selects)| !selects.is_empty() && !passed(read))
        .map(|(read, _)| *read);

    let mut faults = Vec::new();
    for argument in named {
        let name = argument.name.name;
        if let Some(grouping) = function::grouping_in(&argument.value) {
            let problem = format!(
                "`-{term}` would get a grouped number, which is text that no number branch \
                 matches; remove `useGrouping` here and group it inside `-{term}`"
            );
            faults.push((grouping, problem));
        }

        match reads.get(name) {
            Some(selects) if !selects.is_empty() => {
                faults.extend(check_value(term, argument, selects));
            },
            Some(_) => {},
            None => {
                if let Some(open) = open {
                    let problem = format!(
                        "`-{term}` does not read `{name}`, and it chooses by `{open}`; correct the \
                         name"
                    );
                    faults.push((name, problem));
                }
            },
        }
    }

    faults
}

// Returns why the value of `argument` reaches none of the branches of `selects`.
fn check_value<'a>(
    term: &str,
    argument: &NamedArgument<&'a str>,
    selects: &[&[Variant<&str>]],
) -> Option<(&'a str, String)> {
    let name = argument.name.name;
    let mut numbers: Vec<&str> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for variant in selects.iter().flat_map(|variants| variants.iter()) {
        let (keys, key) = match variant.key {
            VariantKey::NumberLiteral { value } => (&mut numbers, value),
            VariantKey::Identifier { name } => (&mut names, name),
        };

        if !keys.contains(&key) {
            keys.push(key);
        }
    }

    let chooses_by_number = || {
        selects
            .iter()
            .any(|variants| branches::chooses_by(variants).0)
    };

    // A plural category, or else the same number, must be among the branches, unless each default
    // stands for the numbers that are not listed.
    let accepts_integer = |value: &str| {
        names.iter().any(|name| branches::is_category(name))
            || numbers
                .iter()
                .any(|key| key.parse::<f64>() == value.parse::<f64>())
            || selects
                .iter()
                .all(|variants| branches::has_named_rest(variants))
    };

    match argument.value {
        InlineExpression::StringLiteral { value } => {
            let text = unescape_unicode_to_string(value);
            if names.contains(&text.as_ref()) {
                return None;
            }

            if text.parse::<i64>().is_ok() && chooses_by_number() {
                if !accepts_integer(&text) {
                    return Some((value, no_branch(term, name, &text, &numbers)));
                }

                let problem = format!(
                    "`-{term}` gets `{name}` as text, which no number branch matches; pass the \
                     number, `{name}: {text}`"
                );

                return Some((value, problem));
            }

            // `*[other]` is there for any other text.
            if selects
                .iter()
                .all(|variants| branches::default_name(variants) == Some("other"))
            {
                return None;
            }

            Some((value, no_branch(term, name, &text, &names)))
        },
        InlineExpression::NumberLiteral { value } => {
            if value.contains('.') {
                // Only a branch that writes the same decimal takes it, such as in `errors.ftl`.
                let written = Number::parse(value);
                if numbers.iter().any(|key| Number::parse(key) == written) {
                    return None;
                }

                let problem = format!(
                    "`{value}` has a decimal point, so no whole number branch of `-{term}` matches \
                     it; remove the point"
                );

                return Some((value, problem));
            }

            if accepts_integer(value) {
                return None;
            }

            let choices = if numbers.is_empty() { &names } else { &numbers };

            Some((value, no_branch(term, name, value, choices)))
        },
        InlineExpression::FunctionReference { .. }
            if function::holds_text(&argument.value) && chooses_by_number() =>
        {
            Some((name, function::TEXT_IN_NUMBER.to_owned()))
        },
        _ => None,
    }
}

fn no_branch(term: &str, name: &str, value: &str, choices: &[&str]) -> String {
    let quoted: Vec<String> = choices.iter().map(|choice| format!("`{choice}`")).collect();
    let pass = match quoted.split_last() {
        Some((last, [])) => format!("pass {last}"),
        Some((last, others)) => format!("pass {} or {last}", others.join(", ")),
        None => format!("pass a number, such as `{name}: 1`"),
    };

    format!("`-{term}` has no branch `{value}` for `{name}`; {pass}")
}
