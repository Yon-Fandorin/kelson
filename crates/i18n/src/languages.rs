//! The languages an application supports and the choice among them.

use std::sync::LazyLock;

#[cfg(feature = "axum")]
use axum::http::{HeaderMap, header::ACCEPT_LANGUAGE};

use crate::{
    Language, header,
    invalid_language::{self, InvalidLanguage},
    language::{kept, with_tag},
    locale,
    matching::best_match,
    tag::Tag,
    terminal,
};

/// The languages an application supports, with the default first.
///
/// Build the list once at startup. It is [`Copy`], and every copy is the same list. Every method
/// chooses from this list, and the `for_*` methods always return one of its languages.
///
/// ```
/// use kelson_i18n::Languages;
///
/// let languages = Languages::new(["en", "ko", "pt-BR"])?;
/// assert_eq!(languages.default_language().as_str(), "en");
/// assert_eq!(languages.for_header("pt-PT, ko;q=0.5").as_str(), "pt-BR");
/// # Ok::<(), kelson_i18n::InvalidLanguage>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Languages(&'static [Language]);

impl Languages {
    /// Creates the list from tags such as `en`, `ko` or `zh-Hant`. The first is the default, and
    /// the order also decides between languages that serve a request equally well.
    ///
    /// A tag is a language with an optional script, region and variants. It is stored in its
    /// usual spelling, so `pt_br` becomes `pt-BR`.
    ///
    /// A list stays in memory until the program ends, which is why [`Language`] and `Languages`
    /// can be [`Copy`]. The same tags in the same order give the list that was built before, so
    /// only different lists add memory. A program that keeps building different lists, such as one
    /// from the preferences of each request, keeps growing; choose from one list instead.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidLanguage`] if the list is empty, if a tag is not a language tag, or if
    /// two tags name the same language.
    pub fn new<T: AsRef<str>>(tags: impl IntoIterator<Item = T>) -> Result<Self, InvalidLanguage> {
        let mut listed: Vec<Tag> = Vec::new();
        for tag in tags {
            let tag = tag.as_ref();
            let Some(parsed) = Tag::parse(tag) else {
                return Err(invalid_language::malformed(tag));
            };

            if listed.contains(&parsed) {
                return Err(invalid_language::repeated(&parsed));
            }

            listed.push(parsed);
        }

        if listed.is_empty() {
            return Err(invalid_language::empty());
        }

        Ok(Self(kept(listed)))
    }

    /// Returns the first language of the list.
    #[must_use]
    pub fn default_language(self) -> Language {
        self.0[0]
    }

    /// Returns the supported languages in the listed order.
    pub fn iter(self) -> impl Iterator<Item = Language> {
        self.0.iter().copied()
    }

    /// Returns the supported language for one tag such as `ko`, `ko-KR` or the POSIX locale
    /// `ko_KR.UTF-8`, and `None` if there is none or `tag` is not a tag.
    ///
    /// The tag itself comes first, then a more specific language, then a parent such as `ko` for
    /// `ko-KR`, then another region or variant of the language. Of several at one step, the one
    /// with more subtags comes first, then one that writes its script, and then the listed order.
    /// At the last step, a language that names no other region comes before all of these.
    ///
    /// Languages in another script are not considered. A Chinese region implies a script, `Hant`
    /// for `HK`, `MO` and `TW` and `Hans` for `CN` and `SG`. When `tag` names or implies a script,
    /// a language that names none, such as `zh`, comes after those in that script. The modifiers
    /// `@cyrillic`, `@devanagari` and `@latin` of a POSIX locale name one too. Extensions such as
    /// `-u-ca-gregory` do not change the language and are left out.
    #[must_use]
    pub fn find(self, tag: &str) -> Option<Language> {
        best_match(&locale::parse(tag)?, self.offered())
    }

    /// Returns what [`Self::find`] gives for `tag`, such as a user's saved choice, or else the
    /// default language.
    #[must_use]
    pub fn for_tag(self, tag: &str) -> Language {
        self.for_tags([tag])
    }

    /// Returns the supported language for the first of `tags` that [`Self::find`] can serve, or
    /// else the default language. Use it for preferences in order without weights, such as the
    /// `navigator.languages` of a browser.
    #[must_use]
    pub fn for_tags<T: AsRef<str>>(self, tags: impl IntoIterator<Item = T>) -> Language {
        tags.into_iter()
            .find_map(|tag| self.find(tag.as_ref()))
            .unwrap_or_else(|| self.default_language())
    }

    /// Returns the language that an `Accept-Language` value prefers.
    ///
    /// Higher weights win, with ties in request order. The most specific range that covers a
    /// language sets its weight, so `fr, fr-CA;q=0.1` ranks `fr-CA` low. A range that covers no
    /// supported language, or only ones in another script, takes a parent or another region, as
    /// [`Self::find`] does, from those that no range covers. If there is one, a closer parent
    /// that a lower range covers comes before it, so `zh-TW,zh-Hant;q=0.9` gives `zh-Hant` even
    /// if `zh` is listed too. With `*` in the header only a parent is taken this way, and `*`
    /// itself stands for the first listed language among those that no other range covers. Items
    /// that cannot be read are skipped.
    ///
    /// A range without a script keeps the script of a higher range of the same language. In
    /// `zh-TW,zh;q=0.9`, which a browser may send, `zh` first asks for `zh-Hant`, and for any
    /// Chinese only when no language serves that. A `q=0` range that names a script also refuses
    /// the regions that imply it, so `zh-Hant;q=0` refuses `zh-TW` unless the header asks for
    /// that region.
    ///
    /// When no range finds a language, this is the first one that the header does not refuse
    /// with `q=0`. When it refuses them all, this is the default language.
    #[must_use]
    pub fn for_header(self, accept_language: &str) -> Language {
        header::select(accept_language, self.offered()).unwrap_or_else(|| self.default_language())
    }

    /// Chooses a language from the request's `Accept-Language` headers.
    ///
    /// Passes all readable values to [`Self::for_header`] as one comma-separated list in
    /// request order. If there are none, returns the default language.
    ///
    /// Add `Accept-Language` to the `Vary` header of a response in this language, so that a
    /// shared cache does not give it to readers of another one.
    #[cfg(feature = "axum")]
    #[must_use]
    pub fn for_headers(self, headers: &HeaderMap) -> Language {
        let accept_language = headers
            .get_all(ACCEPT_LANGUAGE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect::<Vec<_>>()
            .join(",");

        self.for_header(&accept_language)
    }

    /// Returns the language of the user's terminal.
    ///
    /// The first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is not empty names the locale. As in
    /// GNU gettext, the `LANGUAGE` list comes before it and ends at a `C` in it. The `C` and
    /// `POSIX` locales give the default language. When all three are empty or unset, this asks
    /// Windows for the user's preferred languages and gives the default language on other systems;
    /// `LANGUAGE` alone is not read.
    #[must_use]
    pub fn for_terminal(self) -> Language {
        self.for_tags(terminal::requested())
    }

    // Returns each language with its parsed tag.
    fn offered(self) -> impl Iterator<Item = (&'static Tag, Language)> + Clone {
        self.0.iter().copied().map(with_tag)
    }
}

// Builds the list from tags that have been checked, such as those of `texts!`, keeping their
// order and number. A tag that cannot be read, which no caller passes, stands as `und`.
pub fn checked_languages<'a>(tags: impl IntoIterator<Item = &'a str>) -> Languages {
    let mut listed: Vec<Tag> = tags
        .into_iter()
        .map(|tag| Tag::parse(tag).unwrap_or_else(Tag::undetermined))
        .collect();
    // A list needs a default language.
    if listed.is_empty() {
        listed.push(Tag::undetermined());
    }

    Languages(kept(listed))
}

// Returns the list of `en` alone, which serves where an application names no language.
#[doc(hidden)]
pub fn english() -> Languages {
    static ENGLISH: LazyLock<Languages> = LazyLock::new(|| checked_languages(["en"]));

    *ENGLISH
}

#[cfg(test)]
mod tests;
