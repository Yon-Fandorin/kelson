//! Starts the walk at every message and term of one language and collects what its texts need.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
};

use super::{
    summary::Values,
    walk::{Context, Scope, Walk, attribute_key},
};
use crate::texts::{
    problems::Problems,
    translation::{Target, Translation},
};

// What the texts of one language need.
#[derive(Default)]
pub struct Usage<'a> {
    pub values: BTreeMap<&'a str, Values<'a>>,
    // Texts with a mistake on their way, whose values may be incomplete.
    pub incomplete: BTreeSet<&'a str>,
    // Messages that other messages or terms refer to.
    pub referenced: BTreeSet<&'a str>,
    // The values and attributes of the error messages, sorted by key and then attribute.
    pub errors: Vec<ErrorUse<'a>>,
}

// What the value or an attribute of one error message needs.
pub struct ErrorUse<'a> {
    pub target: Target<'a>,
    pub attribute: Option<&'static str>,
    pub variables: Vec<&'a str>,
}

// Checks every message and term of `translation`.
pub fn translation<'a>(translation: &Translation<'a>, problems: &mut Problems) -> Usage<'a> {
    let mut walk = Walk::new(translation);
    let mut usage = Usage::default();

    for (&key, message) in &translation.messages {
        let context = Context {
            scope: Scope::Caller,
            origin: message.id,
            selecting: false,
        };

        let mut summary = walk.start(key.to_owned(), message.value, &context);
        if summary.faulty {
            usage.incomplete.insert(key);
        }

        usage.referenced.append(&mut summary.referenced);
        usage.values.insert(key, summary.values);
    }

    // The caller of an error message passes the arguments of the error, as that of a text does.
    for (attribute, target) in translation.error_patterns() {
        let context = Context {
            scope: Scope::Caller,
            origin: target.key,
            selecting: false,
        };

        let key = attribute_key(target.key, attribute);
        let mut summary = walk.start(key, target.pattern, &context);
        usage.referenced.append(&mut summary.referenced);
        usage.errors.push(ErrorUse {
            target,
            attribute,
            variables: summary.values.into_keys().collect(),
        });
    }

    // Unused terms are checked too, since nothing else would read them.
    for (&name, term) in &translation.terms {
        let context = Context {
            scope: Scope::Unknown,
            origin: name,
            selecting: false,
        };

        let key = format!("-{name}");
        let attributes = term
            .attributes
            .iter()
            .map(|(attribute, &pattern)| (attribute_key(&key, Some(attribute)), pattern));
        for (key, pattern) in iter::once((key.clone(), term.value)).chain(attributes) {
            let mut summary = walk.start(key, pattern, &context);
            usage.referenced.append(&mut summary.referenced);
        }
    }

    for fault in walk.into_faults() {
        let place = translation.place(fault.at);
        problems.push(format!("{place}: {}", fault.problem));
    }

    usage
}
