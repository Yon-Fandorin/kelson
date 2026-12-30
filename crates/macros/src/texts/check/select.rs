//! Checks the selector of a Fluent select expression and walks its branches.

use fluent_syntax::{
    ast::{Expression, InlineExpression, Pattern, PatternElement, Variant, VariantKey},
    unicode::unescape_unicode_to_string,
};

use super::{
    matching::{self, Decimals},
    summary::Summary,
    walk::{Context, Scope, Walk},
};
use crate::texts::{
    branches::{self, chooses_by},
    function::variable,
    plural,
};

impl<'a> Walk<'_, 'a> {
    pub fn select(
        &mut self,
        selector: &'a InlineExpression<&'a str>,
        variants: &'a [Variant<&'a str>],
        context: &Context<'a>,
    ) -> Summary<'a> {
        let counts = counts(selector, &context.scope);
        let tag = &self.translation().tag;
        let decimals = if !self.translation().in_errors(context.origin) {
            Decimals::None
        } else if plural::decimals_follow_cldr(tag) {
            Decimals::Matched
        } else {
            Decimals::AsText
        };

        for fault in matching::check(selector, variants, counts, decimals, tag, context.origin) {
            self.report(fault.at, fault.problem);
        }

        if let InlineExpression::TermReference {
            id,
            attribute: Some(attribute),
            ..
        } = selector
            && let Some(target) = self.translation().term(id.name, Some(attribute.name))
            && let Some((at, problem)) =
                check_attribute(id.name, attribute.name, target.pattern, variants)
        {
            self.report(at, problem);
        }

        let selecting = Context {
            selecting: true,
            ..context.clone()
        };

        let mut total = self.inline(selector, &selecting);
        if let Some(chooser) = variable(selector) {
            if let Some(value) = total.values.get_mut(chooser) {
                let (number, name) = chooses_by(variants);
                value.number = value.number.or(number.then_some(value.at));
                value.name = value.name.or(name.then_some(value.at));
            }

            total.reads.entry(chooser).or_default().push(variants);
            if context.scope.lacks(chooser) {
                total.open = total.open.or(Some(chooser));
            }
        }

        let mut longest = 0;
        // Fluent resolves one of the branches, so none comes after another.
        let mut branches = Summary::default();
        for variant in variants {
            let branch = self.pattern(&variant.value, context);
            longest = longest.max(branch.placeables);
            branches.need(branch);
        }

        self.check_order(&total, &branches);
        total.need(branches);
        total.placeables = total.placeables.saturating_add(longest);

        total
    }
}

// Returns whether `selector` may be a number in `scope`, which chooses by plural category.
fn counts(selector: &InlineExpression<&str>, scope: &Scope) -> bool {
    match selector {
        InlineExpression::NumberLiteral { .. } => true,
        InlineExpression::VariableReference { id } => match scope {
            Scope::Caller => true,
            Scope::Passed(passed) => passed.iter().any(|one| one.number && one.name == id.name),
            Scope::Unknown => false,
        },
        InlineExpression::FunctionReference { arguments, .. } => arguments
            .positional
            .first()
            .is_some_and(|value| counts(value, scope)),
        InlineExpression::Placeable { expression } => match &**expression {
            Expression::Inline(inline) => counts(inline, scope),
            Expression::Select { .. } => false,
        },
        _ => false,
    }
}

// Returns why a select on the attribute `-term.attribute`, whose value is `pattern`, has a number
// branch that it never takes. Fluent reads an attribute as text.
fn check_attribute<'a>(
    term: &str,
    attribute: &str,
    pattern: &Pattern<&str>,
    variants: &[Variant<&'a str>],
) -> Option<(&'a str, String)> {
    let text = written_text(pattern)?;
    if branches::names(variants).any(|name| name == text) {
        return None;
    }

    let is_number = text.parse::<i64>().is_ok();
    let key = variants.iter().find_map(|variant| match variant.key {
        VariantKey::NumberLiteral { value } => Some(value),
        // A count given as text matches no category either.
        VariantKey::Identifier { name } => {
            (is_number && name != "other" && branches::is_category(name)).then_some(name)
        },
    })?;
    let problem = format!(
        "`-{term}.{attribute}` is text, which `[{key}]` never matches; name the branch with a word \
         and write that word in the attribute"
    );

    Some((key, problem))
}

// Returns what `pattern` shows if the file writes all of it out.
fn written_text(pattern: &Pattern<&str>) -> Option<String> {
    let mut text = String::new();
    for element in &pattern.elements {
        match element {
            PatternElement::TextElement { value } => text.push_str(value),
            PatternElement::Placeable {
                expression: Expression::Inline(InlineExpression::NumberLiteral { value }),
            } => text.push_str(value),
            PatternElement::Placeable {
                expression: Expression::Inline(InlineExpression::StringLiteral { value }),
            } => text.push_str(&unescape_unicode_to_string(value)),
            PatternElement::Placeable { .. } => return None,
        }
    }

    Some(text)
}
