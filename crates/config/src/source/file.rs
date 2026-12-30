use std::path::{Path, PathBuf};

use super::{
    Environment, FileFormat, Inputs, Layer,
    profile::{profile_path, select_profile},
};
use crate::Diagnostic;

// What a load takes between the defaults and the environment.
#[derive(Default)]
pub enum SettingsFile {
    // `{name}.toml` in the settings directory, if it exists.
    #[default]
    Named,
    At {
        path: PathBuf,
        optional: bool,
    },
    // The text that the application read from the file at `path`.
    Text {
        path: PathBuf,
        text: String,
    },
    // The settings that the application parsed itself.
    Parsed(Result<Layer, Diagnostic>),
    Skipped,
}

// Returns a layer for each file, in order, and the path used to resolve relative references.
// A missing optional file has none.
pub fn read(
    inputs: &Inputs<'_>,
    variables: &Environment,
) -> Result<(Vec<Layer>, Option<PathBuf>), Diagnostic> {
    let (files, path) = match inputs.file {
        SettingsFile::Named => {
            let path = inputs.directory.join(inputs.names.file());
            // `{name}.toml` is TOML whatever format the application named for a file of its own.
            let files = read_files(inputs, variables, &path, true, None)?;

            (files, Some(path))
        },
        SettingsFile::At { path, optional } => {
            let path = inputs.directory.join(path);
            let files = read_files(inputs, variables, &path, *optional, inputs.format)?;

            (files, Some(path))
        },
        SettingsFile::Text { path, text } => {
            let file = Layer::text(path, text, inputs.format)?;

            (vec![file], Some(inputs.directory.join(path)))
        },
        SettingsFile::Parsed(layer) => (vec![layer.clone()?], None),
        SettingsFile::Skipped => (Vec::new(), None),
    };

    Ok((files, path))
}

// Reads the settings file at `path` and, when a profile is selected, the profile file next to it.
fn read_files(
    inputs: &Inputs<'_>,
    variables: &Environment,
    path: &Path,
    optional: bool,
    format: Option<FileFormat>,
) -> Result<Vec<Layer>, Diagnostic> {
    let profile = select_profile(inputs.profile, inputs.names, variables)?;
    let mut files = Vec::from_iter(Layer::file(path, optional, format)?);
    if let Some(profile) = profile {
        files.extend(Layer::file(&profile_path(path, profile), false, format)?);
    }

    Ok(files)
}
