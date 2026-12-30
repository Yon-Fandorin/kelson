//! Compiles a pattern to pieces within the size limit of one message.

use std::collections::BTreeMap;

use fluent_syntax::ast::{Expression, Pattern, PatternElement};

use super::operand::{Operand, shown};
use crate::texts::{
    cldr::Rule,
    piece::{Piece, push},
    problems::Problems,
    translation::{Target, Translation},
};

// The most that a message may hold with its references and terms in place, in bytes. A branch
// that stays counts, also one that no value chooses, and each placeable counts as one byte.
const MAX_BYTES: usize = 64 * 1024;

// Compiles the messages of one language, whose files have passed the checks: their references
// resolve and form no cycle.
pub struct Compiler<'t, 'a> {
    translation: &'t Translation<'a>,
    pub rule: Option<Rule>,
    // Whether a branch of a message so far is chosen by category while the program runs.
    pub chooses_by_category: bool,
    // Whether the current message is a text, which a program may read in parts.
    is_text: bool,
    // The names of the values that the caller of the current message passes, by place.
    fields: Vec<&'t str>,
    // How many bytes the current message may still grow by.
    room: usize,
}

// A message is longer than `MAX_BYTES`.
pub struct TooLong;

// Where a part of a pattern stands.
#[derive(Clone, Copy, Default)]
pub struct Context<'c, 'a> {
    // The values that the term call around it passes, or `None` where the caller of the message
    // passes them.
    pub passed: Option<&'c BTreeMap<&'a str, Operand>>,
    // Whether it is in a selector, which sees the plain number.
    pub selecting: bool,
}

impl<'t, 'a: 't> Compiler<'t, 'a> {
    pub fn new(translation: &'t Translation<'a>) -> Self {
        Self {
            translation,
            rule: Rule::of(&translation.tag),
            chooses_by_category: false,
            is_text: false,
            fields: Vec::new(),
            room: 0,
        }
    }

    pub fn translation(&self) -> &'t Translation<'a> {
        self.translation
    }

    // Returns whether the current message is a text, which a program may read in parts.
    pub fn is_text(&self) -> bool {
        self.is_text
    }

    // Returns the place of the value `name`, if the caller of the current message passes it.
    pub fn place(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| *field == name)
    }

    // Returns the plural rule, if a message chooses by category while the program runs.
    pub fn into_rule(self) -> Option<Rule> {
        self.rule
            .filter(|rule| self.chooses_by_category && !rule.is_other_only())
    }

    // Returns the pieces of a message or of its attribute, whose values the caller passes under
    // `fields`. It is `None` if the message is too long, which is reported.
    pub fn message(
        &mut self,
        target: Target<'a>,
        attribute: Option<&str>,
        fields: Vec<&'t str>,
        problems: &mut Problems,
    ) -> Option<Vec<Piece>> {
        let Target { key, at, pattern } = target;
        self.is_text = self.translation.messages.contains_key(key);
        self.fields = fields;
        self.room = MAX_BYTES;
        if let Ok(pieces) = self.pattern(pattern, Context::default()) {
            return Some(pieces);
        }

        let attribute = attribute.map_or_else(String::new, |attribute| format!(".{attribute}"));
        problems.push(format!(
            "{}: `{key}{attribute}` grows past {} KiB once its references and terms are in place, \
             counting every branch that stays; shorten it",
            self.translation.place(at),
            MAX_BYTES / 1024
        ));

        None
    }

    // Counts `bytes` towards the length of the message.
    pub fn take(&mut self, bytes: usize) -> Result<(), TooLong> {
        self.room = self.room.checked_sub(bytes).ok_or(TooLong)?;

        Ok(())
    }

    pub fn pattern(
        &mut self,
        pattern: &'a Pattern<&'a str>,
        context: Context<'_, 'a>,
    ) -> Result<Vec<Piece>, TooLong> {
        let mut pieces = Vec::new();
        for element in &pattern.elements {
            match element {
                PatternElement::TextElement { value } => {
                    self.take(value.len())?;
                    push(&mut pieces, Piece::Literal((*value).to_owned()));
                },
                // Counting it bounds what writes nothing too.
                PatternElement::Placeable { expression } => {
                    self.take(1)?;
                    for piece in self.expression(expression, context)? {
                        push(&mut pieces, piece);
                    }
                },
            }
        }

        Ok(pieces)
    }

    pub fn expression(
        &mut self,
        expression: &'a Expression<&'a str>,
        context: Context<'_, 'a>,
    ) -> Result<Vec<Piece>, TooLong> {
        match expression {
            Expression::Inline(inline) => Ok(shown(self.inline(inline, context)?)),
            Expression::Select { selector, variants } => {
                let selecting = Context {
                    selecting: true,
                    ..context
                };

                let selector = self.inline(selector, selecting)?;

                self.select(selector, variants, context)
            },
        }
    }
}
