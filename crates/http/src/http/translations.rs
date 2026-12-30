//! The error translations that `Http::texts` was given.

use std::fmt;

use kelson_i18n::{__private::languages, Catalog, Language, Languages, Texts, Value};

// The `errors.ftl` of each `texts`, the first one asked first.
pub struct Translations(pub Vec<&'static dyn ModuleTexts>);

impl Catalog for Translations {
    fn message(
        &self,
        language: Language,
        key: &str,
        attribute: Option<&str>,
        args: &[(&str, Value<'_>)],
    ) -> Option<String> {
        self.0
            .iter()
            .find_map(|texts| texts.message(language, key, attribute, args))
    }
}

// The `all()` of a `texts!` module, whatever its `Module` is.
pub trait ModuleTexts: Catalog + fmt::Debug {
    // Returns the languages of the module.
    fn languages(&self) -> Languages;
}

impl<T: 'static> ModuleTexts for Texts<T> {
    fn languages(&self) -> Languages {
        languages(self)
    }
}
