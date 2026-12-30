//! The entries of one language by name, with the place of each.

use std::collections::BTreeMap;

use fluent_syntax::ast::Pattern;

use super::written::value_after;
use crate::texts::source::File;

pub struct Translation<'a> {
    pub tag: String,
    pub partial: bool,
    pub files: &'a [File],
    // The texts, which are the messages outside `errors.ftl`.
    pub messages: BTreeMap<&'a str, Message<'a>>,
    // The messages of `errors.ftl`.
    pub errors: BTreeMap<&'a str, ErrorMessage<'a>>,
    pub terms: BTreeMap<&'a str, Term<'a>>,
}

pub struct Message<'a> {
    // The key as written in the file, which also tells where it is.
    pub id: &'a str,
    pub value: &'a Pattern<&'a str>,
}

// The one attribute that a message of `errors.ftl` may have.
pub const HELP: &str = "help";

// A message of `errors.ftl`.
pub struct ErrorMessage<'a> {
    // The key as written in the file, which also tells where it is.
    pub id: &'a str,
    pub value: Option<&'a Pattern<&'a str>>,
    // The `.help`, with its name as written, which tells where it is.
    pub help: Option<(&'a str, &'a Pattern<&'a str>)>,
}

impl<'a> ErrorMessage<'a> {
    fn target(&self, attribute: Option<&str>) -> Option<Target<'a>> {
        let (at, pattern) = match attribute {
            None => (self.id, self.value?),
            Some(HELP) => self.help?,
            Some(_) => return None,
        };

        Some(Target {
            key: self.id,
            at,
            pattern,
        })
    }
}

pub struct Term<'a> {
    pub value: &'a Pattern<&'a str>,
    pub attributes: BTreeMap<&'a str, &'a Pattern<&'a str>>,
}

// A pattern and the names that locate it in the source file.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    // The key of the entry, even for an attribute.
    pub key: &'a str,
    // The attribute name as written, or the key for the value of the entry.
    pub at: &'a str,
    pub pattern: &'a Pattern<&'a str>,
}

impl<'a> Translation<'a> {
    // Resolves a reference to a text, an error message or its help.
    pub fn message(&self, key: &str, attribute: Option<&str>) -> Option<Target<'a>> {
        if let Some(message) = self.messages.get(key) {
            return attribute.is_none().then_some(Target {
                key: message.id,
                at: message.id,
                pattern: message.value,
            });
        }

        self.errors.get(key)?.target(attribute)
    }

    // Lists the values and help of errors in key order, with the value first.
    pub fn error_patterns(&self) -> impl Iterator<Item = (Option<&'static str>, Target<'a>)> {
        self.errors.values().flat_map(|message| {
            [None, Some(HELP)]
                .into_iter()
                .filter_map(|attribute| Some((attribute, message.target(attribute)?)))
        })
    }

    // Resolves a reference to a term or one of its attributes.
    pub fn term(&self, name: &str, attribute: Option<&str>) -> Option<Target<'a>> {
        let (&key, term) = self.terms.get_key_value(name)?;
        let (at, pattern) = match attribute {
            Some(name) => {
                let (&at, &pattern) = term.attributes.get_key_value(name)?;

                (at, pattern)
            },
            None => (key, term.value),
        };

        Some(Target { key, at, pattern })
    }

    // Returns `file:line` of a part of one of the files.
    pub fn place(&self, part: &str) -> String {
        self.files
            .iter()
            .find_map(|file| {
                let range = file.text.substr_range(part)?;

                Some(format!("{}:{}", file.shown, file.line(range.start)))
            })
            .unwrap_or_else(|| self.tag.clone())
    }

    // Returns whether a part of one of the files is in an `errors.ftl`.
    pub fn in_errors(&self, part: &str) -> bool {
        self.files
            .iter()
            .any(|file| file.errors && file.text.substr_range(part).is_some())
    }

    // Returns the value of the message whose key is `id`, as the file writes it.
    pub fn source(&self, id: &str) -> String {
        self.files
            .iter()
            .find_map(|file| {
                let range = file.text.substr_range(id)?;

                Some(value_after(&file.text[range.end..]))
            })
            .unwrap_or_default()
    }
}
