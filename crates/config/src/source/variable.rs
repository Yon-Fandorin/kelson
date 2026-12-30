use std::ffi::OsStr;

use toml::de::DeValue;

use super::{Environment, Layer, depth::MAX_KEY_DEPTH};
use crate::{Diagnostic, diagnostic};

// Returns the input of one variable and, unless its value is double-quoted, the dotted key that
// it sets with the value as written.
pub fn layer(
    name: &str,
    path: &str,
    value: &OsStr,
    variables: &Environment,
) -> Result<(Layer, Option<(String, String)>), Diagnostic> {
    let key = path.to_ascii_lowercase().replace("__", ".");
    if !path
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(diagnostic::new(name, key, "invalid environment key"));
    }

    // BTreeMap order puts parents first. The loader would already have rejected any parent
    // deeper than the limit.
    let prefix_length = name.len() - path.len();
    for (end, _) in path.match_indices("__").take(MAX_KEY_DEPTH) {
        if variables.contains_key(&name[..prefix_length + end]) {
            return Err(diagnostic::new(name, key, "conflicting parent variable"));
        }
    }

    let text = value
        .to_str()
        .ok_or_else(|| diagnostic::new(name, &key, "expected UTF-8"))?;

    if text.starts_with('"')
        && let Ok(parsed) = DeValue::parse(text)
        && let DeValue::String(string) = parsed.into_inner()
    {
        return Ok((Layer::setting(name, &key, string)?, None));
    }

    // A reader that names no type, such as `serde_json::Value`, takes this value, and so does
    // a number or boolean field that it fits. Other fields read the text as written.
    let layer = if let Ok(integer) = text.parse::<i64>() {
        Layer::setting(name, &key, integer)
    } else if let Ok(boolean) = text.parse::<bool>() {
        Layer::setting(name, &key, boolean)
    } else {
        Layer::setting(name, &key, text)
    };

    Ok((layer?, Some((key, text.to_owned()))))
}
