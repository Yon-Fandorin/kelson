use figment::value::Dict;
use serde_json::value::RawValue;

use super::convert::Converter;
use crate::{
    Diagnostic, diagnostic,
    source::{key::format_key, lines::Lines},
};

pub fn parse(text: &str, origin: &str) -> Result<(Dict, Lines), Diagnostic> {
    // A byte order mark is not part of the document.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);

    // This checks the syntax of the whole text.
    let document: &RawValue = serde_json::from_str(text).map_err(|error| {
        let mut diagnostic = diagnostic::new(origin, "", "invalid JSON");
        // Column 0 is just after a line ending, which belongs to the line that it ends.
        let line = error.line() - usize::from(error.column() == 0 && error.line() > 1);
        diagnostic.line = u32::try_from(line).ok();

        diagnostic
    })?;

    let converter = Converter::new(text);
    let Ok(entries) = serde_json::from_str(document.get()) else {
        let mut error = diagnostic::new(origin, "", "expected a JSON object");
        error.line = Some(converter.line(document));

        return Err(error);
    };

    let mut path = Vec::new();
    let mut lines = Lines::default();
    let values = converter
        .table(entries, &mut path, &mut lines)
        .map_err(|reason| {
            let key = format_key(path.iter().map(String::as_str));
            let mut error = diagnostic::new(origin, key, reason);
            error.line = lines.get(&path);

            error
        })?;

    lines.set_start(Some(converter.line(document)));

    Ok((values, lines))
}
