use std::path::{Path, PathBuf};

use super::{
    Environment,
    names::{self, Names},
};
use crate::{Diagnostic, diagnostic};

pub fn select_profile<'a>(
    explicit: Option<&'a str>,
    names: &Names,
    variables: &'a Environment,
) -> Result<Option<&'a str>, Diagnostic> {
    let variable = names.profile_variable();
    let (origin, name) = if let Some(name) = explicit {
        ("overrides", name)
    } else if let Some(value) = variables.get(&variable) {
        (
            variable.as_str(),
            value
                .to_str()
                .ok_or_else(|| diagnostic::new(&variable, "profile", "expected UTF-8"))?,
        )
    } else {
        return Ok(None);
    };

    if !names::is_name(name) {
        return Err(diagnostic::new(origin, "profile", "invalid profile name"));
    }

    Ok(Some(name))
}

// Puts the profile before the extension, so `orders.toml` and `test` give `orders.test.toml`.
pub fn profile_path(path: &Path, profile: &str) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_owned();
    name.push(".");
    name.push(profile);
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }

    path.with_file_name(name)
}
