use std::{collections::BTreeMap, env, ffi::OsString};

use crate::{Diagnostic, diagnostic};

pub type Environment = BTreeMap<String, OsString>;

pub fn process(prefix: &str) -> Result<Environment, Diagnostic> {
    let mut variables = Environment::new();
    for (key, value) in env::vars_os() {
        match key.into_string() {
            Ok(name) => {
                variables.insert(name, value);
            },
            Err(name) if name.as_encoded_bytes().starts_with(prefix.as_bytes()) => {
                return Err(diagnostic::new(prefix, "", "invalid environment key"));
            },
            Err(_) => {},
        }
    }

    Ok(variables)
}
