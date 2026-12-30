use std::path::Path;

use figment::value::Dict;

#[cfg(feature = "json")]
use super::json::parse as parse_json;
#[cfg(feature = "yaml")]
use super::yaml::parse as parse_yaml;
use super::{lines::Lines, toml as toml_source};
use crate::Diagnostic;
#[cfg(not(all(feature = "json", feature = "yaml")))]
use crate::diagnostic;

/// Format of a settings file, for [`Config::format`](crate::Config::format).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FileFormat {
    /// TOML.
    Toml,

    /// [YAML](crate#yaml), which a load reads only with the `yaml` feature.
    Yaml,

    /// [JSON](crate#json), which a load reads only with the `json` feature.
    Json,
}

impl FileFormat {
    // Names YAML for a `.yaml` or `.yml` extension, JSON for `.json` and TOML for any other path.
    fn of(path: &Path) -> Self {
        let has_extension = |name| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case(name))
        };

        if has_extension("yaml") || has_extension("yml") {
            Self::Yaml
        } else if has_extension("json") {
            Self::Json
        } else {
            Self::Toml
        }
    }
}

// Parses the text of the file at `path` as `format`. `None` leaves the format to the extension of
// `path`.
pub fn parse(
    path: &Path,
    text: &str,
    format: Option<FileFormat>,
    origin: &str,
) -> Result<(Dict, Lines), Diagnostic> {
    match format.unwrap_or_else(|| FileFormat::of(path)) {
        FileFormat::Toml => toml_source::parse(text, origin),
        FileFormat::Yaml => parse_yaml(text, origin),
        FileFormat::Json => parse_json(text, origin),
    }
}

#[cfg(not(feature = "yaml"))]
fn parse_yaml(_: &str, origin: &str) -> Result<(Dict, Lines), Diagnostic> {
    let reason = "reading YAML needs the yaml feature of kelson-config";

    Err(diagnostic::new(origin, "", reason))
}

#[cfg(not(feature = "json"))]
fn parse_json(_: &str, origin: &str) -> Result<(Dict, Lines), Diagnostic> {
    let reason = "reading JSON needs the json feature of kelson-config";

    Err(diagnostic::new(origin, "", reason))
}
