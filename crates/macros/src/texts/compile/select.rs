//! Resolves selects with known operands and compiles the remaining branches.

use fluent_syntax::ast::{Variant, VariantKey};

use super::{
    compiler::{Compiler, Context, TooLong},
    operand::{Operand, written},
};
use crate::texts::{
    branches,
    number::Number,
    piece::{Piece, Shown},
};

impl<'t, 'a: 't> Compiler<'t, 'a> {
    pub fn select(
        &mut self,
        selector: Operand,
        variants: &'a [Variant<&'a str>],
        context: Context<'_, 'a>,
    ) -> Result<Vec<Piece>, TooLong> {
        let default = variants.iter().find(|variant| variant.default);
        let on = match selector {
            Operand::Number(number) => {
                let chosen = variants.iter().find(|variant| match variant.key {
                    VariantKey::NumberLiteral { value } => Number::parse(value) == number,
                    VariantKey::Identifier { name } => {
                        branches::is_category(name) && self.category(&number) == name
                    },
                });

                return self.branch(chosen.or(default), context);
            },
            Operand::Text(pieces) => match written(&pieces) {
                Some(text) => {
                    let chosen = variants.iter().find(
                        |variant| matches!(variant.key, VariantKey::Identifier { name } if name == text),
                    );

                    return self.branch(chosen.or(default), context);
                },
                None => Shown::Text(pieces),
            },
            Operand::Field(field) => Shown::Field(field),
            // Grouped digits are text.
            Operand::Grouped(shown) => Shown::Text(vec![Piece::Grouped(shown)]),
            Operand::Missing => return self.branch(default, context),
        };

        let mut branches = Vec::new();
        for (index, variant) in variants.iter().enumerate() {
            // The default is written last, without its key. Its key stays in place too where a
            // later branch could take a number that it takes first.
            if variant.default
                && !variants[index + 1..]
                    .iter()
                    .any(|later| branches::share_a_number(&variant.key, &later.key))
            {
                continue;
            }

            let key = match variant.key {
                VariantKey::Identifier { name } => {
                    self.chooses_by_category |= branches::is_category(name);

                    name.to_owned()
                },
                VariantKey::NumberLiteral { value } => Number::parse(value).key(),
            };

            self.take(key.len())?;
            branches.push((key, self.pattern(&variant.value, context)?));
        }

        let rest = self.branch(default, context)?;
        // With the default alone, nothing is left to choose.
        if branches.is_empty() {
            return Ok(rest);
        }

        Ok(vec![Piece::Select { on, branches, rest }])
    }

    fn branch(
        &mut self,
        variant: Option<&'a Variant<&'a str>>,
        context: Context<'_, 'a>,
    ) -> Result<Vec<Piece>, TooLong> {
        variant.map_or_else(
            || Ok(Vec::new()),
            |variant| self.pattern(&variant.value, context),
        )
    }

    // Returns the plural category of a number that a file writes.
    fn category(&self, number: &Number) -> &'static str {
        self.rule
            .as_ref()
            .map_or("other", |rule| rule.category(&number.text))
    }
}
