use std::{fs, io, path::Path};

use figment::{
    Figment, Metadata, Profile, Provider,
    util::nest,
    value::{Dict, Map, Value},
};
use serde::Serialize;

use super::{
    depth::MAX_KEY_DEPTH,
    format::{self, FileFormat},
    lines::Lines,
    parsed,
};
use crate::{Diagnostic, diagnostic};

#[derive(Clone)]
pub struct Layer {
    origin: String,
    values: Dict,
    // `None` for settings that no file gave. The table is empty for a file that the application
    // parsed.
    lines: Option<Lines>,
}

impl Layer {
    pub fn setting(origin: &str, key: &str, value: impl Serialize) -> Result<Self, Diagnostic> {
        if key.split('.').any(str::is_empty) || key.split('.').count() > MAX_KEY_DEPTH {
            return Err(diagnostic::new(origin, key, "invalid key path"));
        }

        let values = Value::serialize(value)
            .ok()
            .and_then(|value| nest(key, value).into_dict())
            .ok_or_else(|| diagnostic::new(origin, key, "cannot serialize setting"))?;

        Ok(Self {
            origin: origin.to_owned(),
            values,
            lines: None,
        })
    }

    // Returns `None` for an optional file that is missing.
    pub fn file(
        path: &Path,
        optional: bool,
        format: Option<FileFormat>,
    ) -> Result<Option<Self>, Diagnostic> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if optional && error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                let reason = match error.kind() {
                    io::ErrorKind::NotFound => "file not found",
                    io::ErrorKind::PermissionDenied => "permission denied",
                    io::ErrorKind::InvalidData => "expected UTF-8",
                    _ => "cannot read file",
                };

                return Err(diagnostic::new(path.display().to_string(), "", reason));
            },
        };

        Self::text(path, &text, format).map(Some)
    }

    // Reads the text of the file at `path` as `format`. `None` leaves the format to the
    // extension of `path`.
    pub fn text(path: &Path, text: &str, format: Option<FileFormat>) -> Result<Self, Diagnostic> {
        let origin = path.display().to_string();
        let (values, lines) = format::parse(path, text, format, &origin)?;

        Ok(Self {
            origin,
            values,
            lines: Some(lines),
        })
    }

    pub fn parsed(origin: String, settings: impl Serialize) -> Result<Self, Diagnostic> {
        let values = parsed::table(&origin, settings)?;

        Ok(Self {
            origin,
            values,
            lines: Some(Lines::default()),
        })
    }

    // An empty value in a file keeps any table below it, even at the top level.
    pub fn keep_tables_of(&mut self, below: &Figment) {
        if let Some(below) = below.find_value("").ok().and_then(Value::into_dict) {
            drop_empties_over_tables(&mut self.values, &below);
        }
    }

    // Returns the input's name and the lines of its keys.
    pub fn into_lines(self) -> (String, Lines) {
        (self.origin, self.lines.unwrap_or_default())
    }
}

// Only files have a source in addition to their display name.
impl Provider for Layer {
    fn metadata(&self) -> Metadata {
        let metadata = Metadata::named(self.origin.clone());

        if self.lines.is_some() {
            metadata.source("file")
        } else {
            metadata
        }
    }

    fn data(&self) -> Result<Map<Profile, Dict>, figment::Error> {
        Ok(Profile::Default.collect(self.values.clone()))
    }
}

// Removes each empty value of `values` whose key holds a table in `below`.
fn drop_empties_over_tables(values: &mut Dict, below: &Dict) {
    values.retain(|key, value| match (value, below.get(key)) {
        (Value::Empty(..), Some(Value::Dict(..))) => false,
        (Value::Dict(_, fields), Some(Value::Dict(_, below))) => {
            drop_empties_over_tables(fields, below);

            true
        },
        _ => true,
    });
}
