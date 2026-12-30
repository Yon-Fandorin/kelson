//! Reads and writes one YAML document with the [crate's YAML rules](crate#yaml).
//!
//! ```
//! use kelson_format::yaml;
//!
//! let tags: Vec<&str> = yaml::from_str("[yes, 0755]")?;
//! let text = yaml::to_string(&tags)?;
//!
//! assert_eq!(yaml::from_slice::<Vec<String>>(text.as_bytes())?, tags);
//! assert!(yaml::from_str::<bool>("yes").is_err());
//! # Ok::<(), kelson_format::Error>(())
//! ```

use serde::{Deserialize, Serialize};
use serde_saphyr::{Error as ParserError, Options};

use crate::{Error, error};

/// Reads a YAML document. The result may borrow from the text.
///
/// # Errors
///
/// Returns an error if the input is invalid, exceeds a reader limit or does not fit `T`.
/// A second document is rejected unless it consists of an unindented `---` on the last
/// nonblank line.
pub fn from_str<'de, T: Deserialize<'de>>(text: &'de str) -> Result<T, Error> {
    let error = match serde_saphyr::from_str_with_options(text, options(text.len())) {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };

    // An unindented marker on the last line starts a second document without content.
    let first = text
        .trim_end_matches([' ', '\t', '\r', '\n'])
        .strip_suffix("---")
        .filter(|first| first.ends_with('\n'));

    match (error.original_error(), first) {
        (ParserError::MultipleDocuments { .. }, Some(first)) => {
            serde_saphyr::from_str_with_options(first, options(first.len())).map_err(error::yaml)
        },
        _ => Err(error::yaml(error)),
    }
}

/// Reads a YAML document from UTF-8 bytes. The result may borrow from the input.
///
/// # Errors
///
/// Returns an error for invalid UTF-8 or any error from [`from_str`].
pub fn from_slice<'de, T: Deserialize<'de>>(bytes: &'de [u8]) -> Result<T, Error> {
    let text = str::from_utf8(bytes).map_err(|e| error::new("YAML", e))?;

    from_str(text)
}

fn options(input_bytes: usize) -> Options {
    serde_saphyr::options! {
        strict_booleans: true,
        leading_zero_numbers_as_strings: true,
        // Serde libraries can write an enum variant as a tag, such as `!Circle 2`.
        reject_unsupported_tags: false,
        emit_comments: false,
        with_snippet: false,
        alias_limits: serde_saphyr::alias_limits! {
            max_total_replayed_events: 100_000,
        },
        // Bound what aliases and nested anchors add while allowing large documents.
        budget: serde_saphyr::budget! {
            enforce_alias_anchor_ratio: false,
            max_recorded_anchor_events: input_bytes.saturating_add(100_000),
            max_recorded_anchor_bytes: input_bytes.saturating_add(16 * 1024 * 1024),
            max_total_scalar_bytes: input_bytes.saturating_add(16 * 1024 * 1024),
            max_events: usize::MAX,
            max_nodes: usize::MAX,
            max_aliases: usize::MAX,
            max_anchors: usize::MAX,
            max_merge_keys: usize::MAX,
        },
    }
}

/// Writes a value as a YAML document.
///
/// # Errors
///
/// Returns an error if the value cannot be serialized as YAML.
pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String, Error> {
    serde_saphyr::to_string(&value).map_err(|e| error::new("YAML", e))
}
