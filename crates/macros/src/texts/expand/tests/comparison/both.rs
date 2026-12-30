//! One language compiled as `texts!` does, beside the same files in Fluent.

use std::sync::OnceLock;

use kelson_i18n::{
    __private::{
        ErrorText, ErrorTexts, Field as Filled, Translation, Translations, texts, translations,
    },
    Catalog, Localize, Part, Texts, Value,
};
use quote::quote;

use super::reference::Reference;
use crate::texts::{cldr::Rule, expand::tests::support::Package};

// The languages that the cases here use.
const TAGS: [&str; 18] = [
    "en", "ko", "ar", "lt", "ru", "cy", "lv", "pt", "pt-PT", "he", "fil", "gd", "gv", "hi", "am",
    "en-GB", "es", "qaa",
];

// One language, compiled as `texts!` does, beside the same files in Fluent.
pub struct Both {
    // The key and fields of each text, in the order of the variants.
    texts: Vec<(&'static str, Vec<Field>)>,
    // The key, attribute and variables of each error message.
    errors: &'static [ErrorText],
    translations: &'static Translations,
    catalog: Texts<()>,
    pub reference: Reference,
    // What Fluent reads, which a failure shows.
    files: String,
}

// A value of a text.
struct Field {
    name: &'static str,
    variable: &'static str,
    number: bool,
}

// One text with its fields, as `texts!` generates it.
struct Rendered<'a> {
    translations: &'static Translations,
    index: usize,
    fields: &'a [(&'static str, Value<'a>)],
}

impl Localize for Rendered<'_> {
    fn __translations(&self) -> &'static Translations {
        self.translations
    }

    fn __index(&self) -> usize {
        self.index
    }

    fn __field(&self, place: usize) -> Option<(&'static str, Filled<'_>)> {
        let (name, value) = self.fields.get(place)?;
        let field = match value {
            Value::Integer(number) => Filled::Integer(*number),
            Value::Text(text) => Filled::Text(text),
            _ => return None,
        };

        Some((name, field))
    }
}

impl Both {
    // Compiles `app.ftl` and `errors.ftl` of the language `tag`, or returns what `texts!` reports.
    pub fn new(tag: &'static str, app: &str, errors: &str) -> Result<Self, Vec<String>> {
        Self::against(tag, [app, errors], [app, errors])
    }

    // Compiles `files` as `Self::new` does, and gives Fluent the files `for_fluent`.
    pub fn against(
        tag: &'static str,
        files: [&str; 2],
        for_fluent: [&str; 2],
    ) -> Result<Self, Vec<String>> {
        let folder = format!("locales/{tag}");
        let package = Package::new(&[
            (&format!("{folder}/app.ftl"), files[0]),
            (&format!("{folder}/errors.ftl"), files[1]),
        ]);
        let analysis = package.analyze(quote!(::kelson_i18n; "locales", [#tag]));
        if let Some(errors) = analysis.errors {
            return Err(errors.into_iter().map(|error| error.to_string()).collect());
        }

        let language = &analysis.languages[0];

        let index = TAGS.iter().position(|one| *one == tag).expect("a tag");
        let translation = Translation {
            tag,
            text: leak(&language.texts.text),
            starts: language.texts.starts.clone().leak(),
            plural: language.rule.is_some().then(|| CATEGORIES[index]),
        };

        let translations: &'static Translations =
            Box::leak(Box::new(translations(vec![translation].leak())));
        let errors: &'static [ErrorText] = language
            .errors
            .iter()
            .map(|error| ErrorText {
                key: leak(&error.key),
                attribute: error.attribute,
                variables: error
                    .variables
                    .iter()
                    .map(|variable| leak(variable))
                    .collect::<Vec<_>>()
                    .leak(),
                pattern: leak(&error.pattern),
            })
            .collect::<Vec<_>>()
            .leak();
        let compiled = ErrorTexts {
            messages: errors,
            decimal_plurals: language.decimal_plurals,
        };

        Ok(Self {
            texts: analysis
                .variants
                .iter()
                .map(|variant| {
                    let fields = variant
                        .fields
                        .iter()
                        .map(|field| Field {
                            name: leak(&field.name),
                            variable: leak(&field.variable),
                            number: field.number,
                        })
                        .collect();

                    (leak(&variant.key), fields)
                })
                .collect(),
            errors,
            translations,
            catalog: texts(translations, vec![compiled].leak()),
            reference: Reference::new(tag, &for_fluent, language.decimal_plurals),
            files: format!("{tag}:\n{}\n{}", for_fluent[0], for_fluent[1]),
        })
    }

    // Returns what the compiled text `key` shows with `values`, by variable name. Its parts,
    // joined, show the same.
    pub fn text(&self, key: &str, values: &[(&str, Value<'_>)]) -> String {
        let index = self
            .texts
            .iter()
            .position(|(one, _)| *one == key)
            .expect("a text");
        let fields = fields(&self.texts[index].1, values).expect("values of the right kinds");
        let fields: Vec<(&'static str, Value<'_>)> = fields
            .into_iter()
            .map(|(field, value)| (field.name, value))
            .collect();

        let language = self.translations.languages().default_language();
        let rendered = Rendered {
            translations: self.translations,
            index,
            fields: &fields,
        };

        let text = language.text(&rendered).into_owned();
        assert_parts(&language.parts(&rendered), &text, &fields, &self.files);

        text
    }

    // Returns what the compiled error message `key` or its attribute shows with `args`.
    pub fn error(
        &self,
        key: &str,
        attribute: Option<&str>,
        args: &[(&str, Value<'_>)],
    ) -> Option<String> {
        let language = self.translations.languages().default_language();

        self.catalog.message(language, key, attribute, args)
    }

    // Asserts that every text and error message shows the same as in Fluent with `values`, by
    // variable name, and returns how many were compared. A text is left out if a value is not of
    // the kind of its field.
    pub fn assert_same(&self, values: &[(&str, Value<'_>)]) -> usize {
        let mut compared = 0;
        for (key, expected) in &self.texts {
            let Some(passed) = fields(expected, values) else {
                continue;
            };

            let passed: Vec<(&str, Value<'_>)> = passed
                .into_iter()
                .map(|(field, value)| (field.variable, value))
                .collect();
            let fluent = self.reference.message(key, None, &passed);
            assert_eq!(
                Some(self.text(key, values)),
                fluent,
                "{key} with {values:?} in {}",
                self.files
            );
            compared += 1;
        }

        for error in self.errors {
            let (key, attribute) = (error.key, error.attribute);
            assert_eq!(
                self.error(key, attribute, values),
                self.reference.message(key, attribute, values),
                "{key} {attribute:?} with {values:?} in {}",
                self.files
            );
            compared += 1;
        }

        compared
    }
}

// Asserts that `parts` join into `text`, that no literal is empty or follows another, and that
// each value has the name of one of the `fields`. `files` are what a failure shows.
fn assert_parts(parts: &[Part], text: &str, fields: &[(&str, Value<'_>)], files: &str) {
    let mut joined = String::new();
    let mut after_literal = false;
    for part in parts {
        match part {
            Part::Literal(literal) => {
                assert!(
                    !after_literal && !literal.is_empty(),
                    "{parts:?} in {files}"
                );
                after_literal = true;
                joined.push_str(literal);
            },
            Part::Value { name, text, .. } => {
                assert!(
                    fields.iter().any(|(field, _)| field == name),
                    "{parts:?} in {files}"
                );
                after_literal = false;
                joined.push_str(text);
            },
        }
    }

    assert_eq!(joined, text, "{parts:?} in {files}");
}

// Returns the value of each field as `t!` fills it: a number takes an integer, and a string takes
// anything written out. It is `None` if `values` has no such value for a field.
fn fields<'f, 'v>(
    fields: &'f [Field],
    values: &'v [(&str, Value<'_>)],
) -> Option<Vec<(&'f Field, Value<'v>)>> {
    fields
        .iter()
        .map(|field| {
            let (_, value) = values.iter().find(|(name, _)| *name == field.variable)?;
            let value = match value {
                Value::Integer(number) if field.number => Value::Integer(*number),
                _ if field.number => return None,
                Value::Integer(number) => Value::Text(number.to_string().into()),
                Value::Float(number) => Value::Text(number.to_string().into()),
                Value::Text(text) => Value::Text(text.as_ref().into()),
                _ => return None,
            };

            Some((field, value))
        })
        .collect()
}

fn leak(text: &str) -> &'static str {
    text.to_owned().leak()
}

// Returns the plural category of `number` in the language at `N`, by the reader of the rules.
// The functions that `texts!` generates are tested in `kelson-i18n`.
fn category<const N: usize>(number: &str) -> &'static str {
    static RULES: [OnceLock<Option<Rule>>; TAGS.len()] = [const { OnceLock::new() }; TAGS.len()];

    RULES[N]
        .get_or_init(|| Rule::of(TAGS[N]))
        .as_ref()
        .map_or("other", |rule| rule.category(number))
}

const CATEGORIES: [fn(&str) -> &'static str; TAGS.len()] = [
    category::<0>,
    category::<1>,
    category::<2>,
    category::<3>,
    category::<4>,
    category::<5>,
    category::<6>,
    category::<7>,
    category::<8>,
    category::<9>,
    category::<10>,
    category::<11>,
    category::<12>,
    category::<13>,
    category::<14>,
    category::<15>,
    category::<16>,
    category::<17>,
];
