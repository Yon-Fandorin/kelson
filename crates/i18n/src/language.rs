//! A supported language and the languages that can supply its missing translations.

use std::{
    fmt,
    hash::{Hash, Hasher},
    iter,
};

#[cfg(any(doc, feature = "texts"))]
use crate::Languages;
#[cfg(feature = "texts")]
use crate::matching::parents;
use crate::{
    store::{Entry, store},
    tag::Tag,
};

/// A language that the application supports. [`Languages`] creates it.
///
/// It is a reference to what [`Languages::new`] keeps, so it is [`Copy`]: move it into a closure or
/// keep it in the state of a screen as it is. It also knows the default of its list, which stands
/// in where a translation is missing. Two are equal when their tags are.
#[derive(Clone, Copy)]
pub struct Language(&'static Entry);

impl Language {
    /// Returns the tag, such as `ko` or `pt-BR`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        &self.0.name
    }
}

impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        self.0.name == other.0.name
    }
}

impl Eq for Language {}

impl Hash for Language {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.name.hash(state);
    }
}

impl fmt::Debug for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Language").field(&self.as_str()).finish()
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// Keeps a nonempty list of tags in the order given, with the first as the default.
pub fn kept(tags: Vec<Tag>) -> &'static [Language] {
    let default = tags[0].clone();
    let mut store = store();
    // A boxed slice drops the spare capacity that the list would otherwise keep.
    let languages = tags
        .into_iter()
        .map(|tag| Language(store.entry(tag, &default)))
        .collect();

    store.list(languages)
}

// Pairs a language with its parsed tag for matching.
pub fn with_tag(language: Language) -> (&'static Tag, Language) {
    (&language.0.tag, language)
}

// Returns the languages whose translations serve `language`, the best first: itself and its
// parents, then the default of its list and the parents of that. The first call for a language
// works them out, and later ones return the same.
#[doc(hidden)]
pub fn stand_ins(language: Language) -> &'static [Language] {
    let entry = language.0;

    entry.stand_ins.get_or_init(|| {
        let mut tags: Vec<Tag> = Vec::new();
        for first in [&entry.tag, &entry.default] {
            for tag in iter::once(first.clone()).chain(first.parents()) {
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
        }

        let mut store = store();

        tags.into_iter()
            .map(|tag| Language(store.entry(tag, &entry.default)))
            .collect()
    })
}

// Returns the listed languages that stand in for `language`, which is one of them: its parents,
// then the default.
#[cfg(feature = "texts")]
pub fn fallbacks(languages: Languages, language: Language) -> Vec<Language> {
    let mut fallbacks = parents(&language.0.tag, languages.iter().map(with_tag));
    let default = languages.default_language();
    if default != language && !fallbacks.contains(&default) {
        fallbacks.push(default);
    }

    fallbacks
}

#[cfg(test)]
mod tests;
