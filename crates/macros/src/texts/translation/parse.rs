//! Parses one Fluent file and keeps the entries the parser can recover.

use std::borrow::Cow;

use fluent_syntax::{
    ast,
    parser::{self, ErrorKind, ParserError},
};

use super::syntax_error::{safe_to_check, syntax_error};
use crate::texts::{problems::Problems, source::File};

pub type Resource<'a> = ast::Resource<&'a str>;

// Parses one file, reporting each syntax error. The entries that could be read remain, but a file
// with a bad Unicode escape beside other letters keeps none.
pub fn parse<'a>(file: &'a File, problems: &mut Problems) -> Resource<'a> {
    let mut report = |errors: Vec<ParserError>| {
        for message in errors.iter().filter_map(|error| syntax_error(file, error)) {
            problems.push(message);
        }
    };

    let text = file.text.as_str();
    // Only a bad escape makes the text itself unsafe to read.
    if let Cow::Owned(ascii) = safe_to_check(text)
        && let Err((_, errors)) = parser::parse_runtime(ascii.as_str())
        && errors
            .iter()
            .any(|error| matches!(error.kind, ErrorKind::InvalidUnicodeEscapeSequence(_)))
    {
        report(errors);

        return ast::Resource { body: Vec::new() };
    }

    parser::parse_runtime(text).unwrap_or_else(|(resource, errors)| {
        report(errors);

        resource
    })
}
