//! Checks which branches of a select could never match or would match otherwise than the file says.

use fluent_syntax::ast::{InlineExpression, Variant, VariantKey};

use super::fault::Fault;
use crate::texts::{
    branches::{PLURALS, category_in_any_case, chooses_by, is_category, names},
    function::{TEXT_IN_NUMBER, holds_text, variable},
    number, plural,
};

// Which numbers with a fraction a number branch may see.
#[derive(Clone, Copy)]
pub enum Decimals {
    // None, since the values of texts are whole numbers.
    None,
    // An argument of an error may have one, which a branch compares.
    Matched,
    // An argument of an error may have one, which is passed as text, so no number branch matches
    // it.
    AsText,
}

// Returns what is wrong with the branches of a select in the entry `origin` of a file of the
// language `tag`. `counts` says that the selector may be a number, which chooses by its value and
// plural category.
pub fn check<'a>(
    selector: &InlineExpression<&'a str>,
    variants: &[Variant<&'a str>],
    counts: bool,
    decimals: Decimals,
    tag: &str,
    origin: &'a str,
) -> Vec<Fault<'a>> {
    let mut faults = Vec::new();
    // fluent-syntax 0.12 accepts a bare `*` in place of the default branch.
    if !variants.iter().any(|variant| variant.default) {
        let problem = "a select needs a default branch, such as `*[other]`".to_owned();
        faults.push(Fault {
            at: origin,
            problem,
        });
    }

    for variant in variants {
        if let VariantKey::NumberLiteral { value } = variant.key {
            check_number_key(value, decimals, tag, &mut faults);
        }
    }

    check_repeats(variants, &mut faults);
    // A quoted value makes `NUMBER` text even where the selector is no number.
    check_selector(selector, variants, origin, &mut faults);
    if counts {
        check_names(selector, variants, tag, &mut faults);
        check_hidden_numbers(variants, tag, &mut faults);
    }

    faults
}

// Reports a number key that no number matches. Fluent compares the decimals of two numbers too.
fn check_number_key<'a>(
    value: &'a str,
    decimals: Decimals,
    tag: &str,
    faults: &mut Vec<Fault<'a>>,
) {
    if let Err(problem) = number::check_literal(value) {
        faults.push(Fault { at: value, problem });
        return;
    }

    if !value.contains('.') {
        return;
    }

    let problem = match decimals {
        Decimals::None => format!(
            "`[{value}]` never matches, since Fluent compares decimals too and the values of texts \
             are whole numbers; remove the point"
        ),
        Decimals::Matched if value.ends_with('0') => {
            let written = value.trim_end_matches('0').trim_end_matches('.');

            format!(
                "`[{value}]` never matches, since Fluent compares decimals too and no argument is \
                 written with a zero at their end; write `[{written}]`"
            )
        },
        Decimals::Matched => return,
        Decimals::AsText => format!(
            "`[{value}]` never matches in `{tag}`: Fluent's plural rules for it do not treat a \
             number with a fraction as CLDR 48 does, so kelson passes such a number as text; \
             remove the branch"
        ),
    };

    faults.push(Fault { at: value, problem });
}

// Reports a key that an earlier branch has too.
fn check_repeats<'a>(variants: &[Variant<&'a str>], faults: &mut Vec<Fault<'a>>) {
    for (index, variant) in variants.iter().enumerate() {
        let key = match variant.key {
            VariantKey::Identifier { name } => name,
            VariantKey::NumberLiteral { value } => value,
        };

        let repeated = variants[..index].iter().any(|earlier| match earlier.key {
            VariantKey::Identifier { name } => name == key,
            // `[1]` and `[01]` are one number.
            VariantKey::NumberLiteral { value } => {
                matches!(variant.key, VariantKey::NumberLiteral { .. })
                    && value.parse::<f64>() == key.parse::<f64>()
            },
        });
        if repeated {
            let problem = format!("`[{key}]` is listed twice; keep one of them");
            faults.push(Fault { at: key, problem });
        }
    }
}

// Reports a selector that no branch of a whole number matches.
fn check_selector<'a>(
    selector: &InlineExpression<&'a str>,
    variants: &[Variant<&'a str>],
    origin: &'a str,
    faults: &mut Vec<Fault<'a>>,
) {
    let (by_count, _) = chooses_by(variants);
    let value = match selector {
        InlineExpression::FunctionReference { arguments, .. } => {
            match arguments.positional.first() {
                Some(value) if by_count && holds_text(value) => {
                    faults.push(Fault {
                        at: origin,
                        problem: TEXT_IN_NUMBER.to_owned(),
                    });
                    return;
                },
                value => value,
            }
        },
        value => Some(value),
    };

    if let Some(InlineExpression::NumberLiteral { value }) = value
        && value.contains('.')
    {
        let problem = format!(
            "`{value}` has a decimal point, so no whole number branch matches it; remove the point"
        );
        faults.push(Fault { at: value, problem });
    }
}

// Reports names that stop a number from matching, and categories that the language cannot use.
fn check_names<'a>(
    selector: &InlineExpression<&'a str>,
    variants: &[Variant<&'a str>],
    tag: &str,
    faults: &mut Vec<Fault<'a>>,
) {
    // Beside a name that spells no category, such as `[admin]`, the branches choose by name.
    let by_name = names(variants).any(|name| category_in_any_case(name).is_none());
    let mut miscased = false;
    for name in names(variants) {
        if !by_name
            && let Some(category) = category_in_any_case(name)
            && category != name
        {
            let problem = format!(
                "`[{name}]` is not the plural category `{category}`, since Fluent tells the cases \
                 apart; write `[{category}]`"
            );
            faults.push(Fault { at: name, problem });
            miscased = true;
        }
    }

    if miscased {
        return;
    }

    let category = names(variants).find(|name| PLURALS.contains(name));
    if let Some(name) = names(variants).find(|name| !is_category(name)) {
        // Without a category, the branches are chosen by name alone.
        if let Some(category) = category {
            let value = variable(selector)
                .map_or_else(|| "the value".to_owned(), |name| format!("`${name}`"));
            let problem = format!(
                "`[{category}]` is a plural category and `[{name}]` is a name, so {value} would be \
                 text, which no number matches; correct the name, or rename `[{category}]` if both \
                 are names"
            );
            faults.push(Fault { at: name, problem });
        }

        return;
    }

    for name in names(variants).filter(|name| PLURALS.contains(name)) {
        if let Err(problem) = plural::check_category(tag, name) {
            faults.push(Fault { at: name, problem });
        }
    }

    if let Some(other) = names(variants).find(|&name| name == "other") {
        let last_default = variants.last().is_some_and(|variant| {
            variant.default && matches!(variant.key, VariantKey::Identifier { name: "other" })
        });
        if !last_default && let Err(problem) = plural::check_other_position(tag) {
            faults.push(Fault { at: other, problem });
        }
    }
}

// Reports number branches after a plural category, which may take their number first.
fn check_hidden_numbers<'a>(variants: &[Variant<&'a str>], tag: &str, faults: &mut Vec<Fault<'a>>) {
    // Where `[other]` must be last, the rule of its position reports it.
    let other_may_come_first = plural::check_other_position(tag).is_ok();
    let mut first_category = None;
    for variant in variants {
        match variant.key {
            VariantKey::Identifier { name } => {
                let category = PLURALS.contains(&name) || name == "other" && other_may_come_first;
                first_category = first_category.or(category.then_some(name));
            },
            VariantKey::NumberLiteral { value } => {
                if let Some(category) = first_category {
                    let problem = format!(
                        "`[{value}]` comes after `[{category}]`, which may take its number first; \
                         move `[{value}]` above `[{category}]`"
                    );
                    faults.push(Fault { at: value, problem });
                }
            },
        }
    }
}
