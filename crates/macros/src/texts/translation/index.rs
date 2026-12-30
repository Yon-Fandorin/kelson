//! Builds one index for messages and terms and reports duplicate names and invalid attributes.

use std::{borrow::Cow, collections::BTreeMap};

use fluent_syntax::ast;

use super::{
    entries::{ErrorMessage, HELP, Message, Term, Translation},
    parse::Resource,
};
use crate::texts::{function, input::Listed, problems::Problems, source::File};

impl<'a> Translation<'a> {
    pub fn index(
        listed: &Listed,
        files: &'a [File],
        resources: &'a [Resource<'a>],
        problems: &mut Problems,
    ) -> Self {
        let mut translation = Self {
            tag: listed.tag.value(),
            partial: listed.partial,
            files,
            messages: BTreeMap::new(),
            errors: BTreeMap::new(),
            terms: BTreeMap::new(),
        };

        // Fluent keeps messages, terms and functions under one namespace.
        let mut names = BTreeMap::new();
        for entry in resources.iter().flat_map(|resource| &resource.body) {
            let (name, shown) = match entry {
                ast::Entry::Message(message) => (message.id.name, Cow::Borrowed(message.id.name)),
                ast::Entry::Term(term) => (term.id.name, format!("-{}", term.id.name).into()),
                _ => continue,
            };

            if name == function::NAME {
                let place = translation.place(name);
                problems.push(format!(
                    "{place}: `{name}` is a function; choose another name"
                ));
                continue;
            }

            if let Some(first) = names.insert(name, name) {
                problems.push(format!(
                    "{}: `{shown}` is already defined at {}; keep one of them",
                    translation.place(name),
                    translation.place(first)
                ));
                continue;
            }

            match entry {
                ast::Entry::Message(message) if translation.in_errors(name) => {
                    translation.add_error(message, problems);
                },
                ast::Entry::Message(message) => translation.add_message(message, problems),
                ast::Entry::Term(term) => translation.add_term(term, problems),
                _ => {},
            }
        }

        translation
    }

    fn add_message(&mut self, message: &'a ast::Message<&'a str>, problems: &mut Problems) {
        let key = message.id.name;
        if let Some(attribute) = message.attributes.first() {
            problems.push(format!(
                "{}: `{key}.{}` is an attribute, which a text cannot have; make it a message, or \
                 move the help of an error to `errors.ftl`",
                self.place(attribute.id.name),
                attribute.id.name
            ));
        }

        // A message without a value has attributes only, which are reported above.
        if let Some(value) = &message.value {
            self.messages.insert(key, Message { id: key, value });
        }
    }

    fn add_error(&mut self, message: &'a ast::Message<&'a str>, problems: &mut Problems) {
        let key = message.id.name;
        // Only messages for individual error codes can have help text.
        let common = key.starts_with("kelson-kind-") || key.starts_with("kelson-status-");
        let mut help = None;
        for attribute in &message.attributes {
            let name = attribute.id.name;
            let problem = if name != HELP {
                format!(
                    "`{key}.{name}` is never shown, since an error has no attribute but `.{HELP}`"
                )
            } else if common {
                format!(
                    "`{key}.{name}` is never shown, since `{key}` is not the message of a code; put \
                     the help on the message of a code"
                )
            } else if help.replace((name, &attribute.value)).is_some() {
                format!("`{key}.{name}` is defined twice; keep one of them")
            } else {
                continue;
            };

            problems.push(format!("{}: {problem}", self.place(name)));
        }

        self.errors.insert(
            key,
            ErrorMessage {
                id: key,
                value: message.value.as_ref(),
                help,
            },
        );
    }

    fn add_term(&mut self, term: &'a ast::Term<&'a str>, problems: &mut Problems) {
        let mut attributes = BTreeMap::new();
        for attribute in &term.attributes {
            if attributes
                .insert(attribute.id.name, &attribute.value)
                .is_some()
            {
                problems.push(format!(
                    "{}: `-{}.{}` is defined twice; keep one of them",
                    self.place(attribute.id.name),
                    term.id.name,
                    attribute.id.name
                ));
            }
        }

        self.terms.insert(
            term.id.name,
            Term {
                value: &term.value,
                attributes,
            },
        );
    }
}
