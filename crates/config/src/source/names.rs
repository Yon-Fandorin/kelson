//! The names of one application's settings file and environment variables.

use crate::{Diagnostic, diagnostic};

// The application's name, as `Config::name` takes it.
#[derive(Clone, Debug)]
pub struct Names(String);

impl Names {
    pub fn new(name: String) -> Self {
        Self(name)
    }

    // Rejects a name that a file and a variable cannot both carry.
    pub fn check(&self) -> Result<(), Diagnostic> {
        if !is_name(&self.0) {
            return Err(diagnostic::new(
                "overrides",
                "name",
                "invalid application name",
            ));
        }

        Ok(())
    }

    pub fn file(&self) -> String {
        format!("{}.toml", self.0)
    }

    pub fn variable_prefix(&self) -> String {
        self.variable() + "__"
    }

    pub fn profile_variable(&self) -> String {
        self.variable() + "_PROFILE"
    }

    // Returns the variable that sets a dotted key.
    pub fn setting_variable(&self, key: &str) -> String {
        self.variable_prefix() + &key.to_ascii_uppercase().replace('.', "__")
    }

    // Spells the name as variables do.
    fn variable(&self) -> String {
        self.0.to_ascii_uppercase().replace('-', "_")
    }
}

impl Default for Names {
    fn default() -> Self {
        Self("kelson".to_owned())
    }
}

// Tells whether `name` can name an application or a profile.
pub fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
