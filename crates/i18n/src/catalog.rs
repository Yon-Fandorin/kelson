//! Translations that are looked up by key, as those of error messages are.

use std::borrow::Cow;

use crate::Language;

/// Translations of messages by key, such as the messages of errors.
///
/// The `Texts` that the `all()` of a `texts!` module returns implements it with the messages of
/// `errors.ftl`. Implement it for translations from elsewhere, such as a database that changes
/// while the program runs.
/// `kelson_error::Renderer::with_catalog` takes one.
///
/// The caller chooses the lookup order. The error renderer tries the requested language and its
/// parents, then the default language and its parents, skipping duplicates. A catalog answers
/// only for the language it is asked for.
///
/// Replacing a message of kelson in a catalog suppresses its built-in help in that language.
/// See [Translate an error](https://github.com/Yon-Fandorin/kelson/blob/main/crates/error/README.md#translate-an-error)
/// for the order in which the renderer looks for help.
///
/// Error arguments reach a catalog as [`Value`]s. A catalog that words a message by a number needs
/// plural rules that it trusts. `texts!` chooses with those of CLDR. It refuses a category in a
/// language where `fluent-bundle` chooses it otherwise, such as `[few]` in `ar`, so a file words
/// the numbers of that category with its default branch, `*[other]`. In the languages for which
/// `fluent-bundle` differs on numbers with a fraction, a fraction is text, which takes no category.
///
/// ```
/// use kelson_i18n::{Catalog, Language, Languages, Value};
///
/// /// Messages that the program reads from its own store.
/// struct Store;
///
/// impl Catalog for Store {
///     fn message(
///         &self,
///         language: Language,
///         key: &str,
///         attribute: Option<&str>,
///         args: &[(&str, Value<'_>)],
///     ) -> Option<String> {
///         let (name, id) = args.first()?;
///         match (language.as_str(), key, attribute, *name, id) {
///             ("ko", "order-not_found", None, "id", Value::Integer(id)) => {
///                 Some(format!("{id} 주문을 찾을 수 없습니다."))
///             },
///             _ => None,
///         }
///     }
/// }
///
/// let korean = Languages::new(["ko"])?.default_language();
/// let id = [("id", Value::Integer(7))];
/// let message = Store.message(korean, "order-not_found", None, &id);
/// assert_eq!(message.as_deref(), Some("7 주문을 찾을 수 없습니다."));
/// # Ok::<(), kelson_i18n::InvalidLanguage>(())
/// ```
pub trait Catalog: Send + Sync + 'static {
    /// Returns the message `key` in `language` with `args` filled in, or else its attribute
    /// `attribute`, such as the `help` of an error.
    ///
    /// Returns `None` when there is no such translation, and also when it cannot be filled in, for
    /// example because an argument that it shows is missing.
    fn message(
        &self,
        language: Language,
        key: &str,
        attribute: Option<&str>,
        args: &[(&str, Value<'_>)],
    ) -> Option<String>;
}

impl<T: Catalog + ?Sized> Catalog for &'static T {
    fn message(
        &self,
        language: Language,
        key: &str,
        attribute: Option<&str>,
        args: &[(&str, Value<'_>)],
    ) -> Option<String> {
        (**self).message(language, key, attribute, args)
    }
}

/// A value that a message shows or chooses a branch by.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Value<'a> {
    /// A string, or a number written as its digits.
    Text(Cow<'a, str>),

    /// A whole number.
    Integer(i64),

    /// A floating point number.
    Float(f64),
}
