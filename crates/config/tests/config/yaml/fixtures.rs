use kelson_config::{Config, Diagnostic, Settings};
use serde_json::Value;

use crate::fixtures::{Shop, Untyped};

pub fn config() -> Config {
    Config::new().without_environment()
}

pub fn load(text: &str) -> Result<Settings, Diagnostic> {
    config().file_text("app.yaml", text).load()
}

// Returns the section `s` of `text`, which must load.
#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
#[track_caller]
pub fn section_of(text: &str) -> Value {
    let settings = load(text).unwrap();

    settings.section::<Untyped>("s").unwrap().value.value
}

#[expect(clippy::panic, reason = "a helper that only the tests call")]
#[track_caller]
pub fn error_of(text: &str) -> Diagnostic {
    let Err(error) = load(text).and_then(|settings| settings.section::<Shop>("shop")) else {
        panic!("{text:?} was accepted");
    };

    error
}
