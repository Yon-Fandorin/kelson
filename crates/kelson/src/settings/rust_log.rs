//! Reads `RUST_LOG`, the filter variable of most Rust programs, for `telemetry.level`.

use kelson_config::{Config, Settings};
use kelson_telemetry as telemetry;

use super::logging::Logging;

const VARIABLE: &str = "RUST_LOG";

// Lets the report through whatever the configured filter says. No other event has this target.
const REPORT_DIRECTIVE: &str = "kelson::app::rust_log=warn";

// What `RUST_LOG` asks of the app. An empty value counts as unset.
pub enum RustLog {
    Unset,
    Level {
        level: String,
        // The settings variable of `telemetry.level`, which ranks above `RUST_LOG`.
        variable: String,
    },
    // A value that is not a supported filter must not stop the service.
    Unsupported,
}

impl RustLog {
    pub fn read(config: &Config) -> Self {
        let Some(value) = config
            .environment_variable(VARIABLE)
            .filter(|value| !value.is_empty())
        else {
            return Self::Unset;
        };

        match value.into_string() {
            Ok(level) if telemetry::check_level(&level).is_ok() => Self::Level {
                level,
                variable: config.setting_variable("telemetry.level"),
            },
            _ => Self::Unsupported,
        }
    }

    // Replaces the level that `settings` gave, unless it came from a higher source. An
    // unsupported value leaves the level and lets its report through the filter.
    pub fn apply(&self, settings: &Settings, logging: &mut Logging) {
        match self {
            Self::Unset => {},
            Self::Level { level, variable } => {
                let source = settings.setting_origin(&["telemetry", "level"]);
                if source != Some("overrides") && source != Some(variable) {
                    logging.set_level(level);
                }
            },
            Self::Unsupported => logging.add_directive(REPORT_DIRECTIVE),
        }
    }

    // Warns that the value was ignored, if it was unsupported. Call it once logging is installed.
    pub fn report(&self) {
        if matches!(self, Self::Unsupported) {
            tracing::warn!(
                target: "kelson::app::rust_log",
                warning = "RUST_LOG (telemetry.level): unsupported filter, ignored; give each \
                           target a level, as in shop=debug",
                "configuration warning"
            );
        }
    }
}
