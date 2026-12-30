//! Language fallback and compiled messages that checked files cannot produce.

#![cfg(feature = "texts")]

use kelson_i18n::{
    __private::{Field, Translation, Translations, translations},
    Localize,
};

// One text of a module that is not generated, by its place.
struct At(&'static Translations, usize);

impl Localize for At {
    fn __translations(&self) -> &'static Translations {
        self.0
    }

    fn __index(&self) -> usize {
        self.1
    }

    fn __field(&self, _: usize) -> Option<(&'static str, Field<'_>)> {
        None
    }
}

// Builds a module from each language's tag and messages, `None` for one that it lacks, as
// `texts!` writes them.
#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
fn module(written: &[(&'static str, &[Option<&str>])]) -> &'static Translations {
    let compiled: Vec<Translation> = written
        .iter()
        .map(|&(tag, messages)| {
            let mut text = String::new();
            let mut starts = Vec::new();
            for (index, message) in messages.iter().enumerate() {
                if index % 4 == 0 {
                    starts.push(u32::try_from(text.len()).unwrap());
                }

                text.push_str(message.unwrap_or("\u{7}"));
                text.push('\0');
            }

            Translation {
                tag,
                text: text.leak(),
                starts: starts.leak(),
                plural: None,
            }
        })
        .collect();

    Box::leak(Box::new(translations(compiled.leak())))
}

// Returns the text at `index` for the language that the module chooses for `tag`.
fn text(module: &'static Translations, tag: &str, index: usize) -> String {
    let language = module.languages().for_tag(tag);

    language.text(At(module, index)).into_owned()
}

#[test]
fn parents_stand_in_before_the_default_the_most_specific_first() {
    let en = &[Some("en"), Some("en"), Some("en")];
    let module = module(&[
        ("en", en),
        ("zh", &[Some("zh"), Some("zh"), None]),
        ("zh-Hant", &[Some("hant"), None, None]),
        ("zh-Hant-TW", &[None, None, None]),
        ("zh-Hans", &[None, None, None]),
    ]);

    assert_eq!(text(module, "zh-Hant-TW", 0), "hant");
    assert_eq!(text(module, "zh-Hant-TW", 1), "zh");
    assert_eq!(text(module, "zh-Hant-TW", 2), "en");
    // A parent in another script does not stand in.
    assert_eq!(text(module, "zh-Hans", 0), "zh");
}

// With its implied script, `zh-CN` is not a parent of the traditional `zh-Hant-CN`.
#[test]
fn a_parent_of_another_implied_script_does_not_stand_in() {
    let module = module(&[
        ("en", &[Some("en")]),
        ("zh-CN", &[Some("cn")]),
        ("zh-Hant-CN", &[None]),
    ]);

    assert_eq!(text(module, "zh-Hant-CN", 0), "en");
}

#[test]
fn a_message_is_found_past_the_listed_starts() {
    let messages: Vec<String> = (0..11).map(|index| index.to_string()).collect();
    let messages: Vec<Option<&str>> = messages.iter().map(|one| Some(one.as_str())).collect();
    let module = module(&[("en", &messages)]);

    for index in 0..messages.len() {
        assert_eq!(text(module, "en", index), index.to_string());
    }
}

#[test]
fn a_tag_that_cannot_be_read_stands_as_und() {
    let unreadable = module(&[("12", &[Some("A")])]);

    assert_eq!(unreadable.languages().default_language().as_str(), "und");
    assert_eq!(text(unreadable, "en", 0), "A");
    assert_eq!(module(&[]).languages().default_language().as_str(), "und");
}

// `texts!` compiles every text for the default language, so only a mistake of kelson gets here.
#[test]
fn a_text_that_no_language_has_is_empty() {
    let module = module(&[("en", &[Some("A")])]);

    assert_eq!(text(module, "en", 1), "");
    assert_eq!(text(module, "en", 40), "");
}
