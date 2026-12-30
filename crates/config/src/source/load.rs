use std::{collections::HashMap, path::Path};

use figment::Figment;

use super::{
    Environment, FileFormat, Layer, Names, SettingsFile, Snapshot, environment, file,
    reference::References, variable,
};
use crate::Diagnostic;

pub struct Inputs<'a> {
    pub names: &'a Names,
    pub directory: &'a Path,
    pub profile: Option<&'a str>,
    pub file: &'a SettingsFile,
    pub format: Option<FileFormat>,
    pub environment: Option<&'a Environment>,
    pub defaults: &'a [Result<Layer, Diagnostic>],
    pub overrides: &'a [Result<Layer, Diagnostic>],
    pub references: bool,
}

pub fn load(inputs: &Inputs<'_>) -> Result<Snapshot, Diagnostic> {
    inputs.names.check()?;
    let prefix = inputs.names.variable_prefix();
    let process;
    let variables = match inputs.environment {
        Some(entries) => entries,
        None => {
            process = environment::process(&prefix)?;

            &process
        },
    };

    let mut layers = merge(Figment::new(), inputs.defaults)?;

    let (files, settings_path) = file::read(inputs, variables)?;
    let mut lines = HashMap::new();
    for mut file in files {
        file.keep_tables_of(&layers);
        layers = layers.merge(&file);
        let (origin, file_lines) = file.into_lines();
        lines.insert(origin, file_lines);
    }

    // Holds the key and the text of each variable that is not double-quoted, by its name.
    let mut written = HashMap::new();
    for (name, value) in variables {
        if let Some(path) = name.strip_prefix(&prefix) {
            let (variable, text) = variable::layer(name, path, value, variables)?;
            layers = layers.merge(variable);
            if let Some(text) = text {
                written.insert(name.as_str(), text);
            }
        }
    }

    let layers = merge(layers, inputs.overrides)?;
    // Relative file references start at the folder of the settings file.
    let folder = settings_path
        .as_deref()
        .and_then(Path::parent)
        .unwrap_or(inputs.directory);
    let references = inputs
        .references
        .then(|| References::new(variables, folder));

    Snapshot::new(layers, references, lines, &written)
}

fn merge(mut layers: Figment, inputs: &[Result<Layer, Diagnostic>]) -> Result<Figment, Diagnostic> {
    for input in inputs {
        layers = layers.merge(input.as_ref().map_err(Clone::clone)?);
    }

    Ok(layers)
}
