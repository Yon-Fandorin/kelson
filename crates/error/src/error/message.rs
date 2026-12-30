use std::{error::Error as StdError, fmt};

// The text of an error built without an underlying error.
#[derive(Debug)]
pub enum Message {
    // Follows changes to the public message on a one-off error.
    Default(String),
    // An explicit diagnostic for the operator.
    Diagnostic(String),
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default(text) | Self::Diagnostic(text) => f.write_str(text),
        }
    }
}

impl StdError for Message {}
