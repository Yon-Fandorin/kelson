use std::{error::Error, fmt};

/// Configuration error or warning. Both display formats show [`message`](Self::message)
/// when present. Kelson omits rejected values and validation parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    /// File, environment variable, or layer the diagnostic refers to. For what
    /// [`Config::file_text`](crate::Config::file_text) and
    /// [`Config::parsed_file`](crate::Config::parsed_file) take, it is the path or name that
    /// they are given. Values from [`Config::default_value`](crate::Config::default_value) and
    /// [`Config::override_value`](crate::Config::override_value) use `defaults` and
    /// `overrides`.
    ///
    /// Profile name selection errors use `overrides` for names set with
    /// [`Config::profile`](crate::Config::profile) and the profile variable, `KELSON_PROFILE`
    /// by default, for names read from the environment. Errors reading the profile file use its
    /// path. An invalid [`Config::name`](crate::Config::name) uses `overrides`.
    ///
    /// For a missing required key, decoding names the file that supplied the entire
    /// enclosing table, including a table in an array. The table of a top-level key is all the
    /// settings. When they hold no value, the file that the load read supplies them if it read
    /// only one. If no single file supplied the table, the origin is `merged settings`.
    ///
    /// Validation uses the array's source when it sets [`collection`](Self::collection),
    /// even for a missing field in an element. Errors for the whole settings table name
    /// the source that supplied all its values. Tables with mixed sources or no known
    /// source and other missing keys use `merged settings`.
    pub origin: String,

    /// Line in the file that [`origin`](Self::origin) names, counted from 1. It points to
    /// the key or to where the file stops being valid. For a missing required key, decoding
    /// points to the enclosing table. For all the settings, that is where a JSON file opens its
    /// object, and where a YAML file opens its mapping or writes its first key. With
    /// [`collection`](Self::collection), validation points to the array.
    ///
    /// Absent for a source without lines, such as a variable or
    /// [`Config::parsed_file`](crate::Config::parsed_file), for `merged settings`, for an
    /// unreadable file and for the whole table in a TOML file or a YAML file without a document.
    pub line: Option<u32>,

    /// Dotted key, empty for a file-level error and for one that belongs to all the settings
    /// that [`Settings::extract`](crate::Settings::extract) reads. Profile name selection errors
    /// use the fixed key `profile`, and an invalid application name uses `name`. Decoding uses
    /// input indices. Validation uses zero-based positions in the application's collection.
    pub key: String,

    /// Input array containing a validation failure. Use this key to locate the input if the
    /// application reorders or deduplicates elements.
    pub collection: Option<String>,

    /// Fixed reason for the problem, without the rejected value. The wording can change between
    /// releases.
    pub reason: &'static str,

    /// Nonempty message from a failed `${NAME:?message}` reference or validation rule.
    /// Logs and on-screen errors can show this text, so keep values and secrets out of it.
    /// Control characters and line separators appear as escapes such as `\n`.
    pub message: Option<String>,
}

/// Returns a diagnostic without a line, collection or message. A module function keeps this
/// constructor out of the public API.
pub fn new(origin: impl Into<String>, key: impl Into<String>, reason: &'static str) -> Diagnostic {
    Diagnostic {
        origin: origin.into(),
        line: None,
        key: key.into(),
        collection: None,
        reason,
        message: None,
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.origin)?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }

        if let Some(collection) = &self.collection {
            write!(f, " ({collection}, validation path {})", self.key)?;
        } else if !self.key.is_empty() {
            write!(f, " ({})", self.key)?;
        }

        write!(f, ": {}", self.reason)?;
        if let Some(message) = &self.message {
            write!(f, ": {message}")?;
        }

        Ok(())
    }
}

impl Error for Diagnostic {}

// Escapes control characters and line separators so a message cannot break or restyle a log line.
pub fn single_line_message(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }

    let mut line = String::new();
    for character in text.chars() {
        if character.is_control() || matches!(character, '\u{2028}' | '\u{2029}') {
            line.extend(character.escape_default());
        } else {
            line.push(character);
        }
    }

    Some(line)
}
