//! Renders a text as a whole or in parts.

use std::borrow::Cow;

use super::{
    Overflow, Part, Translations,
    pattern::{self, Output, Values},
    shown::Shown,
};
use crate::Language;

/// A text that a [`Language`] renders. [`texts!`](crate::texts) implements it for the `Text` enum
/// that it generates, and a reference to a text is a text too.
///
/// Only that macro implements it: its methods are not part of the public API.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a text",
    label = "expected a `Text` that `texts!` generated"
)]
pub trait Localize {
    // Returns the texts of the module of this one.
    #[doc(hidden)]
    fn __translations(&self) -> &'static Translations;

    // Returns the place of this text among the texts of a language.
    #[doc(hidden)]
    fn __index(&self) -> usize;

    // Returns the name and value of the field at `place`.
    #[doc(hidden)]
    fn __field(&self, place: usize) -> Option<(&'static str, Field<'_>)>;
}

impl<T: Localize + ?Sized> Localize for &T {
    fn __translations(&self) -> &'static Translations {
        (**self).__translations()
    }

    fn __index(&self) -> usize {
        (**self).__index()
    }

    fn __field(&self, place: usize) -> Option<(&'static str, Field<'_>)> {
        (**self).__field(place)
    }
}

// A field of a text.
#[doc(hidden)]
#[derive(Debug)]
pub enum Field<'a> {
    // A number.
    Integer(i64),

    // A string.
    Text(&'a str),
}

impl Language {
    /// Returns `text` in this language. The result borrows from the program if the translation
    /// neither shows a value nor chooses by one and contains no control character below U+0009.
    /// Other translations may be copied.
    ///
    /// The module of the text has its own language list. A language from another list gives the
    /// language that [`Languages::for_tag`](crate::Languages::for_tag) chooses for its tag, which
    /// is the default of the module if none of its languages matches. A message that a partial
    /// language leaves out comes from a parent language, then from the default one.
    ///
    /// Numbers beyond ±(2⁵³−1) are written digit for digit and take the default branch of a
    /// select.
    #[must_use]
    pub fn text(self, text: impl Localize) -> Cow<'static, str> {
        localize(&self, &text, &Overflow::default())
    }

    /// Returns `text` in this language in parts, for a screen that styles the values. Joined, the
    /// parts are what [`Self::text`] returns, and both choose the language and the words alike.
    /// [`t_parts!`](crate::t_parts) converts values on the way, as [`t!`](crate::t) does.
    ///
    /// Each translation puts the values in its own order, so find one by its `name` and not by its
    /// place among the parts. This makes the number bold and nothing else:
    ///
    /// ```
    /// mod text {
    ///     kelson_i18n::texts!("locales", ["en", "ko"]);
    /// }
    /// use kelson_i18n::Part;
    /// use text::Text;
    ///
    /// let korean = text::languages().for_tag("ko-KR");
    /// let greeting = Text::Greeting {
    ///     name: "Ann".to_owned(),
    ///     id: "7".to_owned(),
    /// };
    ///
    /// let mut line = String::new();
    /// for part in korean.parts(greeting) {
    ///     match part {
    ///         Part::Literal(text) => line += &text,
    ///         Part::Value { name: "id", text, .. } => line += &format!("**{text}**"),
    ///         Part::Value { text, .. } => line += &text,
    ///     }
    /// }
    /// assert_eq!(line, "안녕하세요, Ann님(**7**).");
    /// ```
    #[must_use]
    pub fn parts(self, text: impl Localize) -> Vec<Part> {
        localize_parts(&self, &text, &Overflow::default())
    }
}

// Renders `text`, with the numbers that did not fit a field of it in `overflow`.
#[doc(hidden)]
pub fn localize(
    language: &Language,
    // This is not generic, so that a module of many texts holds one copy of what drops them.
    text: &dyn Localize,
    overflow: &Overflow,
) -> Cow<'static, str> {
    let mut whole = Cow::Borrowed("");
    render(*language, text, overflow, &mut whole);

    whole
}

// Renders `text` in parts, with the numbers that did not fit a field of it in `overflow`.
#[doc(hidden)]
pub fn localize_parts(language: &Language, text: &dyn Localize, overflow: &Overflow) -> Vec<Part> {
    let mut parts = Vec::new();
    render(*language, text, overflow, &mut parts);

    parts
}

// Writes `text` in `language`, or else in a language that stands in for it.
fn render(language: Language, text: &dyn Localize, overflow: &Overflow, out: &mut dyn Output) {
    // The macro checked every text and compiled it for the default language, so only a mistake of
    // kelson writes nothing.
    if let Some((translation, message)) = text.__translations().find(language, text.__index()) {
        let values = Filled { text, overflow };
        let _: Option<()> = pattern::write(message, &values, translation.plural, out);
    }
}

// The fields of a text, with the numbers that did not fit them.
struct Filled<'a> {
    text: &'a dyn Localize,
    overflow: &'a Overflow,
}

impl Values for Filled<'_> {
    fn get(&self, place: usize) -> Option<(&'static str, Shown<'_>)> {
        let (name, field) = self.text.__field(place)?;
        let shown = match field {
            Field::Integer(number) => self
                .overflow
                .digits(name)
                .map_or_else(|| Shown::integer(number), Shown::words),
            Field::Text(text) => Shown::words(text),
        };

        Some((name, shown))
    }
}

// Returns the text at `index` of `translations` in `language`, as the program holds it. The
// constants of `Fixed` call it, which `texts!` makes only for a text that no language holds with a
// mark.
#[doc(hidden)]
#[must_use]
pub fn fixed(language: Language, translations: &Translations, index: usize) -> &'static str {
    // As in `render`, only a mistake of kelson finds nothing.
    translations
        .find(language, index)
        .map_or("", |(_, message)| message)
}
