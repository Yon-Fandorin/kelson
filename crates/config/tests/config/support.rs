//! Shared setup and diagnostic checks for the public configuration tests.

use std::error::Error;

use kelson_config::{Config, Diagnostic};
use tempfile::TempDir;

pub const MARKER: &str = "sensitive-test-value";

pub fn isolated(dir: &TempDir) -> Config {
    Config::new().directory(dir.path()).without_environment()
}

pub fn load(dir: &TempDir, text: &str) -> Result<kelson_config::Settings, Diagnostic> {
    isolated(dir).file_text("app.toml", text).load()
}

pub fn assert_redacted(diagnostic: &Diagnostic) {
    assert!(!diagnostic.to_string().contains(MARKER));
    assert!(!format!("{diagnostic:?}").contains(MARKER));
    assert!(diagnostic.source().is_none());
}
