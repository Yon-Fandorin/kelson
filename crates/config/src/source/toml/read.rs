use figment::value::Dict;
use toml::de::DeTable;

use super::{convert::table_values, nesting::check_nesting};
use crate::{
    Diagnostic, diagnostic,
    source::{key::format_key, line_index::LineIndex, lines::Lines},
};

pub fn parse(text: &str, origin: &str) -> Result<(Dict, Lines), Diagnostic> {
    let index = LineIndex::new(text);
    let file_error = |reason, offset: Option<usize>| {
        let mut error = diagnostic::new(origin, "", reason);
        // The end of a file that ends in a line ending is on its last line.
        error.line = offset.map(|offset| index.line(offset.min(text.len().saturating_sub(1))));

        error
    };

    check_nesting(text).map_err(|(reason, offset)| file_error(reason, offset))?;
    let table = DeTable::parse(text).map_err(|error| {
        let offset = error.span().map(|span| span.start);

        file_error("invalid TOML", offset)
    })?;

    let mut path = Vec::new();
    let mut lines = Lines::default();
    let values =
        table_values(table.into_inner(), &mut path, &index, &mut lines).map_err(|reason| {
            let key = format_key(path.iter().map(String::as_str));
            let mut error = diagnostic::new(origin, key, reason);
            error.line = lines.get(&path);

            error
        })?;

    Ok((values, lines))
}
