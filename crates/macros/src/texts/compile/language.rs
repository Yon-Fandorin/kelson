//! Assembles the messages and source locations of each language for code generation.

use super::compiler::Compiler;
use crate::texts::{
    check::{ErrorUse, Usage},
    emit::{ErrorText, Language},
    encode,
    input::Input,
    messages::Messages,
    plural,
    problems::Problems,
    source,
    translation::Translation,
    variants::Variant,
};

pub fn languages<'a>(
    input: &Input,
    translations: &[Translation<'a>],
    usages: &[Usage<'a>],
    variants: &[Variant],
    problems: &mut Problems,
) -> Vec<Language> {
    // After a mistake, references may form a cycle, and the build fails anyway.
    let checked = problems.is_empty();

    translations
        .iter()
        .zip(usages)
        .enumerate()
        .map(|(index, (translation, usage))| {
            let mut compiler = checked.then(|| Compiler::new(translation));
            let texts = match &mut compiler {
                Some(compiler) => compiler.texts(variants, problems),
                None => Messages::default(),
            };

            let errors = usage
                .errors
                .iter()
                .map(|error| error_text(translation, error, compiler.as_mut(), problems))
                .collect();
            // Only the default language, which comes first, lists its texts.
            let checked_texts = if index == 0 {
                translation
                    .messages
                    .values()
                    .map(|message| (message.id.to_owned(), translation.place(message.id)))
                    .collect()
            } else {
                Vec::new()
            };

            Language {
                tag: translation.tag.clone(),
                partial: translation.partial,
                files: translation
                    .files
                    .iter()
                    .map(|file| file.shown.clone())
                    .collect(),
                checked_texts,
                texts,
                errors,
                errors_file: source::errors_file(input, &translation.tag),
                decimal_plurals: plural::decimals_follow_cldr(&translation.tag),
                rule: compiler.and_then(Compiler::into_rule),
            }
        })
        .collect()
}

impl<'t, 'a: 't> Compiler<'t, 'a> {
    fn texts(&mut self, variants: &'t [Variant], problems: &mut Problems) -> Messages {
        let mut texts = Messages::default();
        for variant in variants {
            let fields = variant
                .fields
                .iter()
                .map(|field| field.variable.as_str())
                .collect();
            let pieces = self
                .translation()
                .message(&variant.key, None)
                .and_then(|target| self.message(target, None, fields, problems));
            texts.push(pieces.as_deref());
        }

        texts
    }
}

fn error_text<'a>(
    translation: &Translation<'a>,
    error: &ErrorUse<'a>,
    compiler: Option<&mut Compiler<'_, 'a>>,
    problems: &mut Problems,
) -> ErrorText {
    let pattern = if let Some(compiler) = compiler
        && let Some(pieces) = compiler.message(
            error.target,
            error.attribute,
            error.variables.clone(),
            problems,
        ) {
        encode::pattern(&pieces)
    } else {
        // Keep the declaration after a failed check or a reported size error.
        String::new()
    };

    ErrorText {
        key: error.target.key.to_owned(),
        attribute: error.attribute,
        variables: error
            .variables
            .iter()
            .map(|&name| name.to_owned())
            .collect(),
        place: translation.place(error.target.at),
        pattern,
    }
}
