//! Walks one pattern after another and adds up what each needs. A reference is walked once for each
//! scope, and one that leads back to itself is reported.

use std::collections::BTreeMap;

use fluent_syntax::ast::{Expression, InlineExpression, Pattern, PatternElement};

use super::{fault::Fault, summary::Summary};
use crate::texts::{number, translation::Translation};

// Returns how a problem names a message or its attribute.
pub fn attribute_key(key: &str, attribute: Option<&str>) -> String {
    attribute.map_or_else(|| key.to_owned(), |attribute| format!("{key}.{attribute}"))
}

// Where the variables of a pattern come from.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    // The caller of a text.
    Caller,
    // The named arguments of a term call.
    Passed(Vec<Argument>),
    // A term checked on its own, whose arguments are unknown.
    Unknown,
}

impl Scope {
    // Returns whether a term call leaves out the argument `name`.
    pub fn lacks(&self, name: &str) -> bool {
        matches!(self, Self::Passed(passed) if !passed.iter().any(|one| one.name == name))
    }
}

// A named argument of a term call.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Argument {
    pub name: String,
    // Whether it is a number, which chooses by plural category too.
    pub number: bool,
}

#[derive(Clone)]
pub struct Context<'a> {
    pub scope: Scope,
    // The name of the entry the pattern is in.
    pub origin: &'a str,
    // Whether the pattern only chooses a branch, so that nothing shows it.
    pub selecting: bool,
}

// What has been checked already, for one reference under one scope.
type Checked<'a> = BTreeMap<(String, Scope), Summary<'a>>;

pub struct Walk<'t, 'a> {
    translation: &'t Translation<'a>,
    // The entries on the way to the current one.
    visiting: Vec<String>,
    checked: Checked<'a>,
    faults: Vec<Fault<'a>>,
}

impl<'t, 'a> Walk<'t, 'a> {
    pub fn new(translation: &'t Translation<'a>) -> Self {
        Self {
            translation,
            visiting: Vec::new(),
            checked: BTreeMap::new(),
            faults: Vec::new(),
        }
    }

    pub fn translation(&self) -> &'t Translation<'a> {
        self.translation
    }

    pub fn into_faults(self) -> Vec<Fault<'a>> {
        self.faults
    }

    // Starts a new reference chain at the entry named by `key`.
    pub fn start(
        &mut self,
        key: String,
        pattern: &'a Pattern<&'a str>,
        context: &Context<'a>,
    ) -> Summary<'a> {
        self.visiting = vec![key];

        self.entry(pattern, context)
    }

    // Walks the pattern that `key` names, once for each scope.
    pub fn reference(
        &mut self,
        at: &'a str,
        pattern: &'a Pattern<&'a str>,
        key: String,
        context: &Context<'a>,
    ) -> Summary<'a> {
        if self.visiting.contains(&key) {
            let chain = self.visiting.join(" -> ");
            self.report(
                at,
                format!("`{key}` refers to itself through {chain}; remove one of the references"),
            );

            return Summary::default();
        }

        let reference = (key.clone(), context.scope.clone());
        if let Some(summary) = self.checked.get(&reference) {
            return summary.clone();
        }

        self.visiting.push(key);
        let summary = self.entry(pattern, context);
        self.visiting.pop();
        self.checked.insert(reference, summary.clone());

        summary
    }

    // Walks the pattern of an entry and notes whether it has a mistake.
    fn entry(&mut self, pattern: &'a Pattern<&'a str>, context: &Context<'a>) -> Summary<'a> {
        let before = self.faults.len();
        let mut summary = self.pattern(pattern, context);
        summary.faulty |= self.faults.len() > before;

        summary
    }

    pub fn pattern(&mut self, pattern: &'a Pattern<&'a str>, context: &Context<'a>) -> Summary<'a> {
        let mut total = Summary::default();
        for element in &pattern.elements {
            if let PatternElement::Placeable { expression } = element {
                let mut summary = self.expression(expression, context);
                summary.placeables = summary.placeables.saturating_add(1);
                self.add(&mut total, summary, context.origin);
            }
        }

        total
    }

    // Adds `other`, which Fluent resolves after `total`, and its placeables.
    pub fn add(&mut self, total: &mut Summary<'a>, other: Summary<'a>, origin: &'a str) {
        // Fluent 0.16 can panic while it reports a nested expression over this limit. Texts keep
        // to it, so that a tool that uses Fluent reads them.
        const MAX_PLACEABLES: usize = 100;

        self.check_order(total, &other);
        total.placeables = total.placeables.saturating_add(other.placeables);
        total.need(other);
        if total.placeables > MAX_PLACEABLES {
            self.report(
                origin,
                format!(
                    "`{origin}` expands to more than Fluent's limit of {MAX_PLACEABLES} \
                     placeables; shorten it"
                ),
            );
        }
    }

    // Reports a choice by a missing argument after a term call. Fluent 0.16 then looks for the
    // argument among the values of the text, and fails to render if there is none.
    pub fn check_order(&mut self, before: &Summary<'a>, after: &Summary<'a>) {
        if before.calls
            && let Some(name) = after.open
        {
            self.report(
                name,
                format!(
                    "`${name}` is not passed here, and after a term calls another, Fluent looks \
                     for it among the values of the text; move the select before the call"
                ),
            );
        }
    }

    fn expression(
        &mut self,
        expression: &'a Expression<&'a str>,
        context: &Context<'a>,
    ) -> Summary<'a> {
        match expression {
            Expression::Inline(inline) => self.inline(inline, context),
            Expression::Select { selector, variants } => self.select(selector, variants, context),
        }
    }

    pub fn inline(
        &mut self,
        inline: &'a InlineExpression<&'a str>,
        context: &Context<'a>,
    ) -> Summary<'a> {
        match inline {
            InlineExpression::StringLiteral { .. } => Summary::default(),
            InlineExpression::NumberLiteral { value } => {
                if let Err(problem) = number::check_literal(value) {
                    self.report(value, problem);
                }

                Summary::default()
            },
            InlineExpression::VariableReference { id } => self.variable_reference(id.name, context),
            InlineExpression::MessageReference { id, attribute } => {
                let attribute = attribute.as_ref().map(|attribute| attribute.name);

                self.message_reference(id.name, attribute, context)
            },
            InlineExpression::TermReference {
                id,
                attribute,
                arguments,
            } => {
                let attribute = attribute.as_ref().map(|attribute| attribute.name);

                self.term_reference(id.name, attribute, arguments.as_ref(), context)
            },
            InlineExpression::FunctionReference { id, arguments } => {
                self.function_reference(id.name, arguments, context)
            },
            InlineExpression::Placeable { expression } => self.expression(expression, context),
        }
    }

    pub fn report(&mut self, at: &'a str, problem: String) {
        self.faults.push(Fault { at, problem });
    }
}
