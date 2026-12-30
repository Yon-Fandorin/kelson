//! Resolves an inline expression as far as the files decide it.

use std::collections::BTreeMap;

use fluent_syntax::{
    ast::{CallArguments, InlineExpression},
    unicode::unescape_unicode_to_string,
};

use super::{
    compiler::{Compiler, Context, TooLong},
    operand::{Operand, grouped, literal, lone_value},
};
use crate::texts::{encode, function, number::Number};

impl<'t, 'a: 't> Compiler<'t, 'a> {
    pub fn inline(
        &mut self,
        inline: &'a InlineExpression<&'a str>,
        context: Context<'_, 'a>,
    ) -> Result<Operand, TooLong> {
        let operand = match inline {
            InlineExpression::StringLiteral { value } => {
                self.take(value.len())?;

                literal(unescape_unicode_to_string(value).into_owned())
            },
            InlineExpression::NumberLiteral { value } => {
                self.take(value.len())?;

                Operand::Number(Number::parse(value))
            },
            InlineExpression::VariableReference { id } => match context.passed {
                Some(passed) => {
                    let value = passed.get(id.name).cloned().unwrap_or(Operand::Missing);
                    // What the call passes is written again here.
                    if let Operand::Text(pieces) = &value {
                        self.take(encode::pattern(pieces).len())?;
                    }

                    value
                },
                None => self.place(id.name).map_or(Operand::Missing, Operand::Field),
            },
            InlineExpression::MessageReference { id, attribute } => {
                let attribute = attribute.as_ref().map(|attribute| attribute.name);
                let context = Context {
                    selecting: false,
                    ..context
                };

                let pieces = match self.translation().message(id.name, attribute) {
                    Some(target) => self.pattern(target.pattern, context)?,
                    None => Vec::new(),
                };

                Operand::Text(pieces)
            },
            InlineExpression::TermReference {
                id,
                attribute,
                arguments,
            } => {
                let passed = self.passed(arguments.as_ref(), context)?;
                let attribute = attribute.as_ref().map(|attribute| attribute.name);
                let called = Context {
                    passed: Some(&passed),
                    selecting: false,
                };

                let pieces = match self.translation().term(id.name, attribute) {
                    Some(target) => self.pattern(target.pattern, called)?,
                    None => Vec::new(),
                };

                Operand::Text(pieces)
            },
            // `NUMBER` is the only function.
            InlineExpression::FunctionReference { arguments, .. } => {
                let value = match arguments.positional.first() {
                    Some(value) => self.inline(value, context)?,
                    None => Operand::Missing,
                };

                if function::groups(arguments) && !context.selecting {
                    let value = if self.is_text() {
                        lone_value(value)
                    } else {
                        value
                    };

                    grouped(value)
                } else {
                    value
                }
            },
            InlineExpression::Placeable { expression } => {
                Operand::Text(self.expression(expression, context)?)
            },
        };

        Ok(operand)
    }

    // Returns what a call of a term passes. As in Fluent, every argument is evaluated, also one
    // that the term does not read.
    fn passed(
        &mut self,
        arguments: Option<&'a CallArguments<&'a str>>,
        context: Context<'_, 'a>,
    ) -> Result<BTreeMap<&'a str, Operand>, TooLong> {
        let values = Context {
            selecting: false,
            ..context
        };

        let mut passed = BTreeMap::new();
        for argument in arguments.into_iter().flat_map(|arguments| &arguments.named) {
            let value = self.inline(&argument.value, values)?;
            passed.insert(argument.name.name, value);
        }

        Ok(passed)
    }
}
