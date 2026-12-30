//! What a reference adds to the pattern that holds it.

use fluent_syntax::ast::{CallArguments, InlineExpression};

use super::{
    summary::{Summary, ValueUse},
    term::{self, Reads},
    walk::{Argument, Context, Scope, Walk, attribute_key},
};
use crate::texts::function;

impl<'a> Walk<'_, 'a> {
    pub fn variable_reference(&mut self, name: &'a str, context: &Context<'a>) -> Summary<'a> {
        let mut summary = Summary::default();
        if context.scope == Scope::Caller {
            let used = ValueUse {
                at: name,
                number: None,
                name: None,
            };

            summary.values.insert(name, used);
        } else {
            summary.reads.entry(name).or_default();
        }

        // A missing argument takes the default branch, but a shown one leaves its name.
        if context.scope.lacks(name) && !context.selecting {
            self.report(
                name,
                format!(
                    "`${name}` has no value here, since the term call does not pass it; pass it, as \
                     in `-term({name}: \"..\")`"
                ),
            );
        }

        summary
    }

    // Returns what a reference to the message `name`, or to its `attribute`, adds.
    pub fn message_reference(
        &mut self,
        name: &'a str,
        attribute: Option<&str>,
        context: &Context<'a>,
    ) -> Summary<'a> {
        let key = attribute_key(name, attribute);
        let Some(target) = self.translation().message(name, attribute) else {
            if self.translation().messages.contains_key(name) {
                self.report(
                    name,
                    format!("there is no `{key}`, since a text has no attributes"),
                );
            } else {
                self.report_unknown(name, &key);
            }

            return Summary::default();
        };

        let context = Context {
            scope: context.scope.clone(),
            origin: target.key,
            selecting: false,
        };

        let mut summary = self.reference(name, target.pattern, key, &context);
        summary.referenced.insert(target.key);

        summary
    }

    // Returns what a call of the term `name`, or of its `attribute`, adds.
    pub fn term_reference(
        &mut self,
        name: &'a str,
        attribute: Option<&str>,
        arguments: Option<&'a CallArguments<&'a str>>,
        context: &Context<'a>,
    ) -> Summary<'a> {
        // Values go to the term, so they count as shown also where the term chooses a branch.
        let values = Context {
            selecting: false,
            ..context.clone()
        };

        let mut summary = Summary::default();
        if let Some(arguments) = arguments {
            if !arguments.positional.is_empty() {
                self.report(
                    name,
                    format!(
                        "Fluent ignores this argument of `-{name}`; name it, as in \
                         `-{name}(case: \"..\")`"
                    ),
                );
            }

            for argument in &arguments.positional {
                summary.need(self.inline(argument, &values));
            }
        }

        let named = arguments.map_or(&[][..], |arguments| arguments.named.as_slice());
        let mut passed = Vec::new();
        for argument in named {
            let value = self.inline(&argument.value, &values);
            self.add(&mut summary, value, context.origin);
            passed.push(Argument {
                name: argument.name.name.to_owned(),
                number: matches!(
                    argument.value,
                    InlineExpression::NumberLiteral { .. }
                        | InlineExpression::FunctionReference { .. }
                ),
            });
        }

        // fluent-bundle 0.16 clears a term's arguments after it calls another term.
        if matches!(&context.scope, Scope::Passed(outer) if !outer.is_empty()) {
            self.report(
                name,
                format!("`-{name}` cannot be called from a term that takes arguments"),
            );
        }

        let key = attribute_key(&format!("-{name}"), attribute);
        let Some(target) = self.translation().term(name, attribute) else {
            self.report_unknown(name, &key);

            return summary;
        };

        let called = Context {
            scope: Scope::Passed(passed),
            origin: target.key,
            selecting: false,
        };

        let term = self.reference(name, target.pattern, key, &called);
        for (at, problem) in term::check(name, named, &term.reads) {
            self.report(at, problem);
        }

        // What the term reads stays inside it.
        let shown = Summary {
            reads: Reads::new(),
            open: None,
            ..term
        };

        self.add(&mut summary, shown, context.origin);
        summary.calls = true;

        summary
    }

    pub fn function_reference(
        &mut self,
        name: &'a str,
        arguments: &'a CallArguments<&'a str>,
        context: &Context<'a>,
    ) -> Summary<'a> {
        if name != function::NAME {
            self.report(
                name,
                format!("`{name}` is not a function kelson has; only `NUMBER` is"),
            );
        } else if arguments.positional.len() != 1 {
            self.report(
                name,
                format!(
                    "NUMBER takes one value, as in `NUMBER($count)`, not {}",
                    arguments.positional.len()
                ),
            );
        } else {
            for option in &arguments.named {
                if let Err(problem) = function::check_option(option, &self.translation().tag) {
                    self.report(name, problem);
                }
            }
        }

        let mut summary = Summary::default();
        for argument in &arguments.positional {
            let value = self.inline(argument, context);
            self.add(&mut summary, value, context.origin);
            if name == function::NAME
                && let Some(used) =
                    function::variable(argument).and_then(|name| summary.values.get_mut(name))
            {
                used.number = used.number.or(Some(used.at));
            }
        }

        summary
    }

    fn report_unknown(&mut self, at: &'a str, key: &str) {
        let tag = &self.translation().tag;
        // Other tools write `{name}` for a value, which Fluent reads as a message.
        let value = if key.starts_with('-') || key.contains('.') {
            String::new()
        } else {
            format!(", or write `{{ ${key} }}` for a value")
        };

        // A reference resolves in the files of its own language, also in a partial one.
        let problem = if key.starts_with("kelson-kind-") || key.starts_with("kelson-status-") {
            format!(
                "`{tag}` has no `{key}`, and a file cannot refer to kelson's own messages; define \
                 a term, such as `-missing = ..`, and write `{{ -missing }}`"
            )
        } else {
            format!("`{tag}` has no `{key}`; define it in the `{tag}` folder{value}")
        };

        self.report(at, problem);
    }
}
