//! The translations of error messages in a `texts!` module.

use std::{borrow::Cow, fmt, marker::PhantomData};

use super::{
    Translations,
    pattern::{self, Values},
    shown::Shown,
};
use crate::{
    Catalog, Language, Languages, Value,
    sources::{Checked, Source, Sources},
};

/// The translations of one [`texts!`](crate::texts) module, which its `all()` function returns.
/// `T` is the `Module` that the macro generates, so the translations of a module `text` are
/// `Texts<text::Module>`. Each module has a type of its own. To hold the translations of any of
/// them, use `&'static dyn` [`Catalog`](crate::Catalog).
///
/// As a [`Catalog`](crate::Catalog) it gives the messages of `errors.ftl`.
pub struct Texts<T> {
    translations: &'static Translations,

    // The `errors.ftl` of each language, in the order of the list.
    errors: &'static [ErrorTexts],

    // Stands for the `Module` type, which has what `assert_catalog!` checks.
    module: PhantomData<fn() -> T>,
}

// What a catalog reads of the `errors.ftl` of one language.
#[doc(hidden)]
#[derive(Debug)]
pub struct ErrorTexts {
    // The messages, sorted by key and then attribute.
    pub messages: &'static [ErrorText],

    // Whether Fluent chooses the plural category of a number with a fraction as CLDR does.
    pub decimal_plurals: bool,
}

// The value or one attribute of a message of `errors.ftl`, as it is shown.
#[doc(hidden)]
#[derive(Debug)]
pub struct ErrorText {
    // The key of the message.
    pub key: &'static str,

    // The attribute, or `None` for the value.
    pub attribute: Option<&'static str>,

    // The variables that it shows or chooses by, also through the messages it refers to.
    pub variables: &'static [&'static str],

    // The message with its references put in place, as `texts::pattern` reads it.
    pub pattern: &'static str,
}

impl<T> fmt::Debug for Texts<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Texts")
            .field("languages", &self.translations.languages())
            .finish_non_exhaustive()
    }
}

// Joins the texts of a module with the messages of its errors.
#[doc(hidden)]
pub fn texts<T>(translations: &'static Translations, errors: &'static [ErrorTexts]) -> Texts<T> {
    Texts {
        translations,
        errors,
        module: PhantomData,
    }
}

impl<T: 'static> Catalog for Texts<T> {
    fn message(
        &self,
        language: Language,
        key: &str,
        attribute: Option<&str>,
        args: &[(&str, Value<'_>)],
    ) -> Option<String> {
        let index = self.translations.position(language)?;
        let errors = self.errors.get(index)?;

        // Only `errors.ftl` can supply an error translation.
        let find = |error: &ErrorText| (error.key, error.attribute).cmp(&(key, attribute));
        let error = errors
            .messages
            .get(errors.messages.binary_search_by(find).ok()?)?;

        let values = Arguments {
            names: error.variables,
            args,
            decimal_plurals: errors.decimal_plurals,
        };

        let plural = self.translations.get(index)?.plural;
        let mut message = Cow::Borrowed("");
        pattern::write(error.pattern, &values, plural, &mut message)?;

        Some(message.into_owned())
    }
}

impl<T: Checked> Sources for Texts<T> {
    fn sources(&self) -> &'static [Source] {
        T::SOURCES
    }
}

// Returns the languages of `texts`.
#[doc(hidden)]
pub fn languages<T>(texts: &Texts<T>) -> Languages {
    texts.translations.languages()
}

// The arguments of an error, which a message finds by name.
struct Arguments<'a> {
    // The names that the message uses, by place.
    names: &'static [&'static str],
    args: &'a [(&'a str, Value<'a>)],

    // Whether a number with a fraction chooses by its plural category in the language.
    decimal_plurals: bool,
}

impl Values for Arguments<'_> {
    fn get(&self, place: usize) -> Option<(&'static str, Shown<'_>)> {
        let name = *self.names.get(place)?;
        // The last one of a name counts, as in a map.
        let (_, value) = self.args.iter().rev().find(|(one, _)| *one == name)?;
        let shown = match value {
            Value::Text(text) => Shown::words(text),
            Value::Integer(number) => Shown::integer(*number),
            Value::Float(number) => Shown::float(*number, self.decimal_plurals),
        };

        Some((name, shown))
    }
}
