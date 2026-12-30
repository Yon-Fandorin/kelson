//! Merges the languages into the variants of the enum.

use std::collections::{BTreeMap, BTreeSet};

use syn::Ident;

use super::{
    check::{Usage, ValueUse},
    documentation::doc,
    problems::Problems,
    translation::Translation,
};

pub struct Variant {
    pub name: String,
    pub key: String,
    pub fields: Vec<Field>,
    // Whether another message shows this one, so that the app need not construct it.
    pub referenced: bool,
    pub doc: String,
}

pub struct Field {
    // The name of the field, without `r#`.
    pub name: String,
    // Whether the name is a keyword, which the field writes as `r#type`.
    pub raw: bool,
    // The name of the variable in the files.
    pub variable: String,
    pub number: bool,
}

// Returns one variant for each message outside `errors.ftl` in the first (default) language.
pub fn merge(
    translations: &[Translation<'_>],
    usages: &[Usage<'_>],
    problems: &mut Problems,
) -> Vec<Variant> {
    let Some(default) = translations.first() else {
        return Vec::new();
    };

    let referenced: BTreeSet<&str> = usages
        .iter()
        .flat_map(|usage| usage.referenced.iter().copied())
        .collect();
    let mut names = BTreeMap::new();
    let mut variants = Vec::new();
    for (&key, message) in &default.messages {
        let name = pascal_case(key);
        let place = default.place(message.id);
        if name == "Self" {
            problems.push(format!(
                "{place}: `{key}` would be the variant `Self`, which is a keyword; rename it"
            ));
            continue;
        }

        if let Some(first) = names.insert(name.clone(), message.id) {
            problems.push(format!(
                "{place}: `{key}` and `{first}` ({}) both become the variant `{name}`; rename one",
                default.place(first)
            ));
            continue;
        }

        variants.push(Variant {
            name,
            key: key.to_owned(),
            fields: fields(key, translations, usages, problems),
            referenced: referenced.contains(key),
            doc: doc(key, translations),
        });
    }

    variants
}

// Returns the values of `key`. One is a number if any language uses it as one.
fn fields(
    key: &str,
    translations: &[Translation<'_>],
    usages: &[Usage<'_>],
    problems: &mut Problems,
) -> Vec<Field> {
    let Some(values) = usages[0].values.get(key) else {
        return Vec::new();
    };

    let mut fields: Vec<Field> = Vec::new();
    for (&variable, in_default) in values {
        let uses = || {
            translations
                .iter()
                .zip(usages)
                .filter_map(|(translation, usage)| {
                    let value: &ValueUse<'_> = usage.values.get(key)?.get(variable)?;

                    Some((translation, *value))
                })
        };

        let number = uses().find_map(|(translation, value)| Some(translation.place(value.number?)));
        let chosen = uses().find_map(|(translation, value)| Some(translation.place(value.name?)));
        if let (Some(number), Some(chosen)) = (&number, &chosen) {
            problems.push(format!(
                "{chosen}: `${variable}` chooses a branch by name here, but is a number at \
                 {number}; use one kind"
            ));
        }

        let name = variable.replace('-', "_");
        let place = translations[0].place(in_default.at);
        if matches!(name.as_str(), "self" | "Self" | "super" | "crate" | "_") {
            problems.push(format!(
                "{place}: `${variable}` cannot name a value in Rust; rename it"
            ));
            continue;
        }

        if let Some(first) = fields.iter().find(|field| field.name == name) {
            problems.push(format!(
                "{place}: `${variable}` and `${}` both become the value `{name}`; rename one",
                first.variable
            ));
            continue;
        }

        let raw = is_keyword(&name);
        fields.push(Field {
            name,
            raw,
            variable: variable.to_owned(),
            number: number.is_some(),
        });
    }

    fields
}

fn pascal_case(key: &str) -> String {
    key.split(['-', '_'])
        .flat_map(|word| {
            let mut letters = word.chars();

            letters
                .next()
                .map(|first| first.to_ascii_uppercase())
                .into_iter()
                .chain(letters)
        })
        .collect()
}

fn is_keyword(name: &str) -> bool {
    // `gen` is reserved since the 2024 edition, which syn does not know.
    name == "gen" || syn::parse_str::<Ident>(name).is_err()
}
