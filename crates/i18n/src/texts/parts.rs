//! A text in parts, for a screen that styles the values apart from the words.

use std::borrow::Cow;

use super::pattern::Output;

/// A part of a text, which [`Language::parts`](crate::Language::parts) and
/// [`t_parts!`](crate::t_parts) return.
///
/// A text consists of what its translation writes and of the values that it shows, so these two
/// variants are all there can be.
///
/// A value loses its name where a translation groups it together with something else: with
/// `greeting = Hi { $name }`, all that `{ NUMBER(greeting, useGrouping: "true") }` shows is a
/// [`Literal`](Self::Literal). A number that is grouped by itself is a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// What the translation writes, also through the messages and terms that it refers to and the
    /// branches that it chose. No two of them follow each other, and none is empty.
    Literal(Cow<'static, str>),

    /// A value that the text shows. A value that only chooses a branch is not shown.
    #[non_exhaustive]
    Value {
        /// The name of the field that holds the value: `count` for `$count`, `user_name` for
        /// `$user-name` and `type`, without `r#`, for `$type`.
        name: &'static str,

        /// The value as the text shows it, such as `1,234`.
        text: String,
    },
}

impl Output for Vec<Part> {
    fn literal(&mut self, text: Cow<'static, str>) {
        if text.is_empty() {
            return;
        }

        match self.last_mut() {
            Some(Part::Literal(before)) => *before += text,
            _ => self.push(Part::Literal(text)),
        }
    }

    fn value(&mut self, name: &'static str, text: Cow<'_, str>) {
        let text = text.into_owned();
        self.push(Part::Value { name, text });
    }
}
