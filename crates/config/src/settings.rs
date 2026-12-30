use std::{fmt, iter};

use figment::value::Value;
use serde::de::DeserializeOwned;
use validator::Validate;

use crate::{Diagnostic, decode, source::Snapshot, validation};

/// Merged settings, with references replaced unless
/// [`Config::without_references`](crate::Config::without_references) is set.
pub struct Settings(Snapshot);

/// One validated section, or all the settings that [`Settings::extract`] reads, with the decoding
/// warnings.
#[non_exhaustive]
pub struct Section<T> {
    /// The application's settings.
    pub value: T,

    /// One `unknown key` diagnostic for each key that no field of `T` takes, such as a
    /// misspelled one, and for each value that is read as `IgnoredAny`, in the order they are
    /// read. A type that buffers its input, such as one with `flatten`, can drop a key without
    /// one.
    pub warnings: Vec<Diagnostic>,
}

// Defining this conversion here keeps the `Settings` constructor private.
impl Snapshot {
    pub fn into_settings(self) -> Settings {
        Settings(self)
    }
}

impl Settings {
    /// Deserializes and validates a top-level section by its literal name.
    ///
    /// An empty value from a file reads as an empty table here.
    /// Read each section the application uses before starting the service.
    /// See [`Section::warnings`] for the keys that no field takes.
    /// Types that buffer input, such as those using `flatten`, can consume unknown
    /// keys without warning.
    ///
    /// A number or boolean field also decodes a string that is one reference, and a variable's
    /// value, as described under [numbers and booleans](crate#numbers-and-booleans).
    ///
    /// # Errors
    ///
    /// Returns a `missing section` diagnostic if the section is absent, and a diagnostic
    /// if decoding or validation fails. Decoding errors prevent validation.
    /// Decoding fails for an empty [`SecretString`](crate::SecretString).
    ///
    /// At each level, validation selects the lexicographically first field name
    /// reported by the validator. For an array, it selects the smallest reported
    /// position. For a field with multiple rule failures, it reports the first one.
    ///
    /// Validation uses Rust field names. With `rename` or `alias`, a failure can point to
    /// `merged settings` or to an unrelated input with the Rust field's name.
    /// Avoid `__all__` and `_tmp_validator` as field names. The validator reserves
    /// them and can report a nested failure at the enclosing struct.
    /// When the validator reports a position within a map, the
    /// diagnostic stops at the map because the position gives no key.
    /// Use an order-preserving type such as `Vec` for array positions to match
    /// the input. Convert to a set after validation if you need file indices.
    ///
    /// # Panics
    ///
    /// Validator 0.21 can panic if a validation rule or deserializer supplies an
    /// integer outside `i64::MIN` through `u64::MAX` as an error parameter.
    pub fn section<T: DeserializeOwned + Validate>(
        &self,
        name: &str,
    ) -> Result<Section<T>, Diagnostic> {
        let section = self.0.section(name)?;

        self.read(&section, vec![name.to_owned()])
    }

    /// Deserializes and validates all the settings as one type.
    ///
    /// Use [`Self::section`] when each part of the application reads its own section, and this
    /// method when one type names every top-level key. `T` takes what
    /// [`Config::load`](crate::Config::load) merged from files, defaults, variables and overrides.
    /// An `Option` field reads `null` as `None`, even at the top level. Warnings
    /// and errors use full keys such as `server.port`.
    ///
    /// Ordinary named structs report an `unknown key` warning for each extra key.
    /// With `deny_unknown_fields`, an extra key is an error.
    /// Maps and types that buffer input, such as untagged enums and structs with `flatten`,
    /// can consume keys silently. Use [`Self::unknown_sections`] to check a fixed list of names.
    ///
    /// Validating `T` runs the rules of a field's type only if the field has
    /// `#[validate(nested)]`. `T` needs `Validate` even with no rules of its own, while a type
    /// inside it needs that only for rules. Match Rust field names to input keys. As with
    /// [`Self::section`], a rename or alias can hide the source of a validation error or
    /// point to a different input.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic if decoding or validation fails, as [`Self::section`] does. A missing
    /// top-level key is a `missing required key`, not a `missing section`, and names a file as
    /// [`Diagnostic::origin`] describes. An error that belongs to all the settings, such as a
    /// failed struct-level rule of `T` or a wrong type inside a `flatten` field, has an empty
    /// key. It names the source that supplied all the settings, or `merged settings` if
    /// there is no single source.
    ///
    /// # Panics
    ///
    /// Validator 0.21 can panic as described for [`Self::section`].
    ///
    /// # Example
    ///
    /// ```
    /// use kelson_config::{Config, serde::Deserialize, validator::Validate};
    ///
    /// #[derive(Deserialize, Validate)]
    /// #[serde(crate = "kelson_config::serde")]
    /// #[validate(crate = "kelson_config::validator")]
    /// struct AppConfig {
    ///     #[validate(nested)]
    ///     server: Server,
    ///     tools: Tools,
    /// }
    ///
    /// #[derive(Deserialize, Validate)]
    /// #[serde(crate = "kelson_config::serde")]
    /// #[validate(crate = "kelson_config::validator")]
    /// struct Server {
    ///     #[validate(range(min = 1))]
    ///     port: u16,
    /// }
    ///
    /// // A type without rules does not need `Validate`.
    /// #[derive(Deserialize)]
    /// #[serde(crate = "kelson_config::serde")]
    /// struct Tools {
    ///     shell: bool,
    /// }
    ///
    /// fn main() -> Result<(), Box<dyn std::error::Error>> {
    ///     let settings = Config::new()
    ///         .without_files()
    ///         .default_value("tools.shell", false)
    ///         .environment([("KELSON__SERVER__PORT", "8080")])
    ///         .load()?;
    ///
    ///     let config = settings.extract::<AppConfig>()?;
    ///     assert_eq!(config.value.server.port, 8080);
    ///     assert!(!config.value.tools.shell);
    ///     assert!(config.warnings.is_empty());
    ///
    ///     Ok(())
    /// }
    /// ```
    pub fn extract<T: DeserializeOwned + Validate>(&self) -> Result<Section<T>, Diagnostic> {
        self.read(&self.0.root, Vec::new())
    }

    // Decodes and validates `value`, which is at `path` from the top of the settings.
    fn read<T: DeserializeOwned + Validate>(
        &self,
        value: &Value,
        path: Vec<String>,
    ) -> Result<Section<T>, Diagnostic> {
        let (decoded, ignored) = decode::value::<T>(value, &path, &self.0.texts)
            .map_err(|error| decode::decoding_failure(&self.0, error))?;

        decoded.validate().map_err(|errors| {
            let failure = validation::failure(&errors, value, path);

            self.0.validation_error(failure)
        })?;

        let warnings = ignored
            .iter()
            .map(|keys| self.0.diagnose(keys, "unknown key"))
            .collect();

        Ok(Section {
            value: decoded,
            warnings,
        })
    }

    /// Returns a diagnostic for each top-level name absent from `known`, in key order.
    /// Names are literal and case sensitive. This does not decode any sections.
    #[must_use]
    pub fn unknown_sections(&self, known: &[&str]) -> Vec<Diagnostic> {
        self.0
            .section_names()
            .filter(|name| !known.contains(name))
            .map(|name| self.diagnostic(name, &[], "unknown section"))
            .collect()
    }

    /// Locates an error found after decoding.
    ///
    /// `section` is a top-level key, also for a value that [`Self::extract`] read. Pass literal
    /// input keys and zero-based array indices as separate components. An empty path selects the
    /// section itself. Use a fixed reason without values.
    ///
    /// This method looks up the exact path. A missing key or a table with multiple sources
    /// uses `merged settings` without a line, even if one file supplied the enclosing table.
    #[must_use]
    pub fn diagnostic(&self, section: &str, path: &[&str], reason: &'static str) -> Diagnostic {
        let path: Vec<&str> = iter::once(section).chain(path.iter().copied()).collect();

        self.0.diagnose(&path, reason)
    }

    /// Returns the name of the default, variable or override that supplied a value, if any.
    /// This method is outside the public API contract.
    // The framework uses this to resolve log level precedence.
    #[doc(hidden)]
    #[must_use]
    pub fn setting_origin(&self, path: &[&str]) -> Option<&str> {
        self.0.setting_origin(path)
    }
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings").finish_non_exhaustive()
    }
}

impl<T> fmt::Debug for Section<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Section")
            .field("warnings", &self.warnings)
            .finish_non_exhaustive()
    }
}
