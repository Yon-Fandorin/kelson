//! The error of a list of languages that cannot be used.

use std::{error, fmt};

use crate::tag::Tag;

/// Why a list of languages cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidLanguage(Problem);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    Empty,
    Malformed(String),
    Repeated(String),
}

// Refuses a list without a language.
pub fn empty() -> InvalidLanguage {
    InvalidLanguage(Problem::Empty)
}

// Refuses `tag`, which is not a language tag.
pub fn malformed(tag: &str) -> InvalidLanguage {
    InvalidLanguage(Problem::Malformed(tag.to_owned()))
}

// Refuses `tag`, which an earlier one of the list names too.
pub fn repeated(tag: &Tag) -> InvalidLanguage {
    InvalidLanguage(Problem::Repeated(tag.to_string()))
}

impl fmt::Display for InvalidLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Problem::Empty => f.write_str("no language is listed"),
            Problem::Malformed(tag) => write!(f, "`{tag}` is not a language tag"),
            Problem::Repeated(tag) => write!(f, "`{tag}` is listed twice"),
        }
    }
}

impl error::Error for InvalidLanguage {}
