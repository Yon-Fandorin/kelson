//! The branches of a select and what their keys choose by.

use fluent_syntax::ast::{Variant, VariantKey};

// The plural categories of CLDR, without `other`, which a name can also be.
pub const PLURALS: [&str; 5] = ["zero", "one", "two", "few", "many"];

// Returns whether the branches choose by count and whether they choose by name.
pub fn chooses_by(variants: &[Variant<&str>]) -> (bool, bool) {
    let literal = has_numbers(variants);
    // A category in another case is a mistake, which is reported, and not a name.
    let name = !has_named_rest(variants)
        && names(variants).any(|name| category_in_any_case(name).is_none());
    // `[one]` beside `[admin]` is a name, not a count.
    let plural = !name
        && names(variants)
            .any(|name| category_in_any_case(name).is_some_and(|category| category != "other"));

    (literal || plural, name)
}

// Returns whether numbers choose every branch but the default, whose name then stands for the
// numbers that are not listed, as `*[more]` does.
pub fn has_named_rest(variants: &[Variant<&str>]) -> bool {
    let mut identifiers = variants.iter().filter_map(|variant| match variant.key {
        VariantKey::Identifier { name } => Some((name, variant.default)),
        VariantKey::NumberLiteral { .. } => None,
    });

    has_numbers(variants)
        && matches!(
            (identifiers.next(), identifiers.next()),
            (Some((name, true)), None) if category_in_any_case(name).is_none()
        )
}

// Returns the name of the default branch, if it has one.
pub fn default_name<'a>(variants: &[Variant<&'a str>]) -> Option<&'a str> {
    variants.iter().find_map(|variant| match variant.key {
        VariantKey::Identifier { name } if variant.default => Some(name),
        _ => None,
    })
}

// Returns the names of the branches, in the order of the file.
pub fn names<'a, 's>(
    variants: &'a [Variant<&'s str>],
) -> impl Iterator<Item = &'s str> + use<'a, 's> {
    variants.iter().filter_map(|variant| match variant.key {
        VariantKey::Identifier { name } => Some(name),
        VariantKey::NumberLiteral { .. } => None,
    })
}

// Returns whether a number may choose the branch `name` by its plural category.
pub fn is_category(name: &str) -> bool {
    name == "other" || PLURALS.contains(&name)
}

// Returns the plural category that `name` spells, whatever its case.
pub fn category_in_any_case(name: &str) -> Option<&'static str> {
    PLURALS
        .into_iter()
        .chain(["other"])
        .find(|category| category.eq_ignore_ascii_case(name))
}

// Returns whether one number can take both keys, which is so where one writes its value and the
// other names its plural category. Two keys of one kind cannot, since a select lists a key once.
pub fn share_a_number(one: &VariantKey<&str>, other: &VariantKey<&str>) -> bool {
    match (one, other) {
        (VariantKey::NumberLiteral { .. }, VariantKey::Identifier { name })
        | (VariantKey::Identifier { name }, VariantKey::NumberLiteral { .. }) => is_category(name),
        _ => false,
    }
}

fn has_numbers(variants: &[Variant<&str>]) -> bool {
    variants
        .iter()
        .any(|variant| matches!(variant.key, VariantKey::NumberLiteral { .. }))
}
