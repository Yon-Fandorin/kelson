use std::fmt;

#[cfg(feature = "otlp")]
use crate::otlp::{OtlpConfig, ValidatedOtlp};
use crate::{Error, subscriber::Filter};

/// Output format for tracing events written to standard error.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    /// Human-readable, multiline output without terminal colors.
    #[default]
    Pretty,

    /// One JSON object per line, with event fields under `fields`.
    /// An event or span field named `error` recorded as a `dyn std::error::Error`
    /// includes its source messages in `error.sources` if it has any.
    Json,
}

/// Settings for [`init`](crate::init). They default to `info` and [`Format::Pretty`].
#[derive(Clone)]
#[must_use]
pub struct Config {
    format: Format,
    level: String,
    #[cfg(feature = "otlp")]
    otlp: Option<OtlpConfig>,
}

impl Config {
    /// Selects the output format.
    pub fn format(mut self, format: Format) -> Self {
        self.format = format;

        self
    }

    /// Sets the initial filter. [`init`](crate::init) validates it before installation.
    ///
    /// Use a comma-separated list of levels and `target=level` directives, as in
    /// `warn,shop=info,shop::db=debug`. Levels are `off`, `error`, `warn`, `info`,
    /// `debug`, and `trace` (case insensitive). Target prefixes are case sensitive
    /// and may contain letters, digits, `_`, `-`, `.`, and `:`. The prefix `shop`
    /// matches both `shop::db` and `shopfront`. The longest prefix wins.
    /// For repeated directives the last one wins. Without a global level,
    /// unmatched targets are disabled.
    ///
    /// This subset of `RUST_LOG` requires an explicit level for each target.
    /// A misspelled level such as `deubg` fails instead of enabling a target.
    pub fn level(mut self, level: impl Into<String>) -> Self {
        self.level = level.into();

        self
    }

    /// Enables OTLP in addition to standard error. [`init`](crate::init) validates the settings.
    #[cfg(feature = "otlp")]
    pub fn otlp(mut self, config: OtlpConfig) -> Self {
        self.otlp = Some(config);

        self
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            format: Format::default(),
            level: "info".to_owned(),
            #[cfg(feature = "otlp")]
            otlp: None,
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

// Validate the filter and collector settings before starting the standard error writer.
pub struct ValidatedConfig {
    pub format: Format,
    pub filter: Filter,
    #[cfg(feature = "otlp")]
    pub otlp: Option<ValidatedOtlp>,
}

impl TryFrom<Config> for ValidatedConfig {
    type Error = Error;

    fn try_from(config: Config) -> Result<Self, Error> {
        Ok(Self {
            format: config.format,
            filter: Filter::new(&config.level)?,
            #[cfg(feature = "otlp")]
            otlp: config.otlp.map(ValidatedOtlp::try_from).transpose()?,
        })
    }
}

/// Checks that [`Config::level`] takes `level`, without installing anything. `kelson::App` calls
/// this function, which may change without notice because it is outside the public API contract.
///
/// # Errors
///
/// Returns [`Error::InvalidLevel`] for an unsupported directive.
#[doc(hidden)]
pub fn check_level(level: &str) -> Result<(), Error> {
    Filter::new(level).map(drop)
}
