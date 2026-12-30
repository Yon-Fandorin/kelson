//! The table of compiled texts and the languages that stand in for each other.
//! `texts::messages` in `kelson-macros` writes this table with the same `NEXT`, `MISSING` and
//! `STRIDE`.

use std::iter;

use super::plural::Plural;
use crate::{Language, Languages, language::fallbacks, languages::checked_languages};

// The mark that ends each message of a language.
const NEXT: char = '\0';

// All of a message that the language does not have.
const MISSING: &str = "\u{7}";

// The number of messages between listed starting positions.
const STRIDE: usize = 4;

// The messages of one language as `texts!` compiled them.
#[derive(Debug)]
pub struct Translation {
    // The tag, such as `ko`.
    pub tag: &'static str,

    // The texts in the order of the variants, as `pattern` reads them.
    pub text: &'static str,

    // Where every fourth text starts.
    pub starts: &'static [u32],

    // The plural rule, if a text or an error of the language chooses by category.
    pub plural: Option<Plural>,
}

impl Translation {
    // Returns the message at `index` unless this language lacks it.
    fn message(&self, index: usize) -> Option<&'static str> {
        let start = usize::try_from(*self.starts.get(index / STRIDE)?).ok()?;

        self.text
            .get(start..)?
            .split(NEXT)
            .nth(index % STRIDE)
            .filter(|message| *message != MISSING)
    }
}

// The texts of one `texts!` module.
#[derive(Debug)]
pub struct Translations {
    languages: Languages,

    // One for each language, in the order of the list.
    compiled: &'static [Translation],

    // The indexes of the languages that stand in for each one.
    fallbacks: Box<[Box<[usize]>]>,
}

impl Translations {
    // Returns the languages of the module.
    #[must_use]
    pub fn languages(&self) -> Languages {
        self.languages
    }

    // Returns the position of `language` in the list, or `None` if it is absent.
    #[must_use]
    pub fn position(&self, language: Language) -> Option<usize> {
        self.languages.iter().position(|one| one == language)
    }

    // Returns the translation at `position` in the list.
    #[must_use]
    pub fn get(&self, position: usize) -> Option<&'static Translation> {
        self.compiled.get(position)
    }

    // Returns the text at `index` in `language`, or else in a language that stands in for it, with
    // the translation that holds it.
    #[must_use]
    pub fn find(
        &self,
        language: Language,
        index: usize,
    ) -> Option<(&'static Translation, &'static str)> {
        // The language of another list is matched by its tag.
        let chosen = self
            .position(language)
            .or_else(|| self.position(self.languages.for_tag(language.as_str())))
            .unwrap_or_default();
        let fallbacks = self
            .fallbacks
            .get(chosen)
            .map_or(&[][..], |fallbacks| fallbacks);

        iter::once(chosen)
            .chain(fallbacks.iter().copied())
            .find_map(|position| {
                let translation = self.get(position)?;
                let message = translation.message(index)?;

                Some((translation, message))
            })
    }
}

// Lists the languages of what `texts!` compiled, the default first.
pub fn translations(compiled: &'static [Translation]) -> Translations {
    let languages = checked_languages(compiled.iter().map(|translation| translation.tag));
    let fallbacks = languages
        .iter()
        .map(|language| {
            fallbacks(languages, language)
                .into_iter()
                .filter_map(|fallback| languages.iter().position(|listed| listed == fallback))
                .collect()
        })
        .collect();

    Translations {
        languages,
        compiled,
        fallbacks,
    }
}
