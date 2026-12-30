use std::{error, fmt};

#[cfg(feature = "yaml")]
use serde_saphyr::{MessageFormatter, UserMessageFormatter};
#[cfg(feature = "toml")]
use toml::de;

/// An error choosing a format, reading a document or writing a value.
///
/// The message fits on one line and may include a value, key or tag from the input.
/// It omits surrounding lines of input. The parser error is not available through `source()`.
///
/// For a file that holds secrets, report only the position:
///
/// ```
/// # #[cfg(feature = "json")]
/// # {
/// use kelson_format::Format;
///
/// let error = Format::Json.decode::<u32>("\n  \"hunter2\"").unwrap_err();
/// let place = match (error.line(), error.column()) {
///     (Some(line), Some(column)) => format!("line {line}, column {column}"),
///     _ => "an unknown position".to_owned(),
/// };
///
/// assert_eq!(format!("invalid value at {place}"), "invalid value at line 2, column 11");
/// # }
/// ```
#[derive(Debug)]
pub struct Error {
    message: String,
    line: Option<usize>,
    column: Option<usize>,
}

pub fn new(format: &str, reason: impl fmt::Display) -> Error {
    Error {
        message: format!("{format}: {reason}").replace(['\r', '\n'], " "),
        line: None,
        column: None,
    }
}

#[cfg(feature = "json")]
pub fn json(input: &[u8], error: serde_json::Error) -> Error {
    let line = error.line();
    let column = error.column();

    // Serde JSON includes the byte column in its message. Print the character column once.
    let message = error.to_string();
    let suffix = format!(" at line {line} column {column}");
    let mut result = new("JSON", message.strip_suffix(&suffix).unwrap_or(&message));
    result.line = (line != 0).then_some(line);
    if line > 0 && column > 0 {
        // Count through the reported byte. At EOF it can be the last byte of a character.
        result.column = input
            .split(|&b| b == b'\n')
            .nth(line - 1)
            .and_then(|row| row.get(..column))
            .map(character_count);
    }

    result
}

#[cfg(feature = "toml")]
pub fn toml(input: &[u8], error: de::Error) -> Error {
    let mut result = new("TOML", error.message());
    if let Some(prefix) = error.span().and_then(|span| input.get(..span.start)) {
        let mut lines = prefix.rsplit(|&b| b == b'\n');
        result.column = lines.next().map(|row| character_count(row) + 1);
        result.line = Some(lines.count() + 1);
    }

    result
}

#[cfg(feature = "yaml")]
pub fn yaml(error: serde_saphyr::Error) -> Error {
    let reason = UserMessageFormatter.format_message(error.original_error());
    let mut result = new("YAML", reason);
    if let Some(location) = error.location() {
        result.line = usize::try_from(location.line()).ok().filter(|&n| n > 0);
        result.column = usize::try_from(location.column()).ok().filter(|&n| n > 0);
    }

    result
}

#[cfg(any(feature = "json", feature = "toml"))]
fn character_count(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes).chars().count()
}

impl Error {
    /// Returns the one-based line number, if the parser reported one.
    pub fn line(&self) -> Option<usize> {
        self.line
    }

    /// Returns the one-based column in Unicode characters, if the parser reported one.
    pub fn column(&self) -> Option<usize> {
        self.column
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(line) = self.line {
            write!(f, " at line {line}")?;
        }

        if let Some(column) = self.column {
            write!(f, " column {column}")?;
        }

        Ok(())
    }
}

impl error::Error for Error {}
