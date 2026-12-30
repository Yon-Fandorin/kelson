//! Where the messages of one render come from: each language in turn, the application's
//! translation before kelson's own.

use kelson_i18n::{__private::stand_ins, Catalog, Language, Value};

use super::messages::{self, Wording};

// The translations for the language of one request.
pub struct Lookup<'a> {
    // The application's translations, the first of which is asked first in each language.
    catalogs: [Option<&'a dyn Catalog>; 2],
    // The languages to try, the best first.
    languages: &'static [Language],
}

impl<'a> Lookup<'a> {
    pub fn new(catalogs: [Option<&'a dyn Catalog>; 2], language: Language) -> Self {
        Self {
            catalogs,
            languages: stand_ins(language),
        }
    }

    // Returns the message `key` of the first language that has it, and that language.
    //
    // `own` is the text that the error carries. For kelson's codes it is kelson's English, so it
    // stands there in place of the built-in message and has no language to name.
    pub fn message(
        &self,
        key: &str,
        args: &[(&str, Value<'_>)],
        own: Option<&str>,
    ) -> Option<(String, Option<Language>)> {
        self.first(key, key, args, own)
    }

    // Returns the message of an error with the message key `key`, as `Self::message` does, with
    // kelson's own message for `status`.
    pub fn detail(
        &self,
        key: &str,
        status: u16,
        args: &[(&str, Value<'_>)],
        own: Option<&str>,
    ) -> Option<(String, Option<Language>)> {
        self.first(key, messages::key_at(key, status), args, own)
    }

    // Looks up `key` in the catalog and `built_in` among kelson's own messages.
    fn first(
        &self,
        key: &str,
        built_in: &str,
        args: &[(&str, Value<'_>)],
        own: Option<&str>,
    ) -> Option<(String, Option<Language>)> {
        for &language in self.languages {
            if let Some(text) = self.translation(language, key, None, args) {
                return Some((text, Some(language)));
            }

            let Some((wording, _)) = messages::find(language.as_str(), built_in) else {
                continue;
            };

            if let Some(own) = own.filter(|_| language.as_str() == "en") {
                return Some((own.to_owned(), None));
            }

            let text = match wording {
                Wording::Text(text) => Some(text.to_owned()),
                Wording::Kind(kind) => self.kind(language, kind),
            };

            if let Some(text) = text {
                return Some((text, Some(language)));
            }
        }

        None
    }

    // Returns the help of an error with the message key `key` and the status `status` from the
    // first language that has one, or else `own`, the help that the error carries.
    pub fn help(
        &self,
        key: &str,
        status: u16,
        args: &[(&str, Value<'_>)],
        own: Option<&str>,
    ) -> Option<String> {
        let built_in = messages::key_at(key, status);
        for &language in self.languages {
            if let Some(help) = self.translation(language, key, Some("help"), args) {
                return Some(help);
            }

            let Some((_, help)) = messages::find(language.as_str(), built_in) else {
                continue;
            };

            // As in `message`, the error's own text is kelson's English.
            if own.is_some() && language.as_str() == "en" {
                break;
            }

            // An application that words the message anew replaces its help too.
            if let Some(help) = help
                && self.translation(language, key, None, args).is_none()
            {
                return Some(help.to_owned());
            }
        }

        own.map(str::to_owned)
    }

    fn translation(
        &self,
        language: Language,
        key: &str,
        attribute: Option<&str>,
        args: &[(&str, Value<'_>)],
    ) -> Option<String> {
        // Iterating by value avoids calling the `message` implementation for `&'static T`.
        self.catalogs
            .into_iter()
            .flatten()
            .find_map(|catalog| catalog.message(language, key, attribute, args))
    }

    // Returns the message of a kind in `language`, the application's if it has one.
    fn kind(&self, language: Language, key: &str) -> Option<String> {
        self.translation(language, key, None, &[]).or_else(|| {
            match messages::find(language.as_str(), key)? {
                (Wording::Text(text), _) => Some(text.to_owned()),
                (Wording::Kind(_), _) => None,
            }
        })
    }
}
