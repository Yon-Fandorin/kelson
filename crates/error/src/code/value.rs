use std::fmt;

use serde::Serialize;

/// A machine-readable error code, such as `order.not_found`.
///
/// Codes are a public contract: once published, a code keeps its meaning. The derive generates a
/// constant for each code (`OrderError::NOT_FOUND`), and the constants work as `match` patterns.
///
/// ```
/// # use kelson_error::Code;
/// const NOT_FOUND: Code<'static> = Code::new("order.not_found");
/// let code = Code::new("order.not_found");
/// assert!(matches!(code, NOT_FOUND));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct Code<'a>(&'a str);

impl<'a> Code<'a> {
    /// Wraps a code string. The derive checks the format at compile time; [`is_valid_code`]
    /// checks it at run time.
    #[must_use]
    pub const fn new(code: &'a str) -> Self {
        Self(code)
    }

    /// Returns the code as a string.
    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.0
    }

    /// Returns the part before the first dot, or the whole code if there is no dot.
    #[must_use]
    pub fn prefix(self) -> &'a str {
        self.0.split_once('.').map_or(self.0, |(prefix, _)| prefix)
    }

    /// Returns a Fluent message key derived from the code.
    ///
    /// Dots become `-`, hyphens become `--`, and digit-leading codes gain a `code---` prefix.
    #[must_use]
    pub fn message_key(self) -> String {
        let mut key = String::new();
        if self.0.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            key.push_str("code---");
        }

        for character in self.0.chars() {
            match character {
                '.' => key.push('-'),
                '-' => key.push_str("--"),
                other => key.push(other),
            }
        }

        key
    }
}

impl<'a> From<&'a str> for Code<'a> {
    fn from(code: &'a str) -> Self {
        Self::new(code)
    }
}

impl fmt::Display for Code<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl PartialEq<str> for Code<'_> {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for Code<'_> {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

/// Returns whether `code` consists of ASCII letters, digits, and underscores, with optional single
/// dots or hyphens separating nonempty segments. Each segment starts with a letter or digit.
#[must_use]
pub fn is_valid_code(code: &str) -> bool {
    code.split(['.', '-']).all(|segment| {
        segment.starts_with(|first: char| first.is_ascii_alphanumeric())
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}
