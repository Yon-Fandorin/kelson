use std::{env, ffi::OsString, fmt, path::PathBuf};

#[cfg(feature = "schema")]
use schemars::{JsonSchema, Schema, generate::SchemaSettings};
use serde::Serialize;

#[cfg(feature = "schema")]
use crate::schema;
use crate::{
    diagnostic::Diagnostic,
    settings::Settings,
    source::{self, Environment, FileFormat, Inputs, Layer, Names, SettingsFile, Snapshot},
};

/// Builder that collects inputs for a configuration load. Reuse the builder to reread files
/// after a correction.
#[derive(Default)]
#[must_use]
pub struct Config {
    names: Names,
    directory: PathBuf,
    profile: Option<String>,
    file: SettingsFile,
    format: Option<FileFormat>,
    environment: Option<Environment>,
    defaults: Vec<Result<Layer, Diagnostic>>,
    overrides: Vec<Result<Layer, Diagnostic>>,
    without_references: bool,
}

impl Config {
    /// Creates a builder that reads the current directory and process environment at load time.
    pub fn new() -> Self {
        Self::default()
    }

    /// Names the application's settings files and environment variables in place of `kelson`.
    /// With `orders`, [`Self::load`] reads `orders.toml`, `orders.{profile}.toml`,
    /// `ORDERS_PROFILE` and the `ORDERS__` variables.
    ///
    /// A name is ASCII letters, digits, `-` and `_`, and `load` rejects any other. Variables
    /// spell it in upper case with `_` for `-`, so `my-app` reads `MY_APP__` variables.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.names = Names::new(name.into());

        self
    }

    /// Looks for both settings files in this directory, without searching its parents.
    ///
    /// Relative paths given to [`Self::file`], [`Self::optional_file`] and [`Self::file_text`]
    /// start here too, and so do relative [`${file:path}` references](crate#referenced-files)
    /// when none of the three chose a file.
    ///
    /// The directory is the current one by default. An application that sets another and also
    /// takes a path from its command line makes that path absolute first, for example with
    /// [`std::path::absolute`].
    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = directory.into();

        self
    }

    /// Selects a profile explicitly, overriding the profile variable, `KELSON_PROFILE` by
    /// default.
    pub fn profile(mut self, profile: impl Into<String>) -> Self {
        self.profile = Some(profile.into());

        self
    }

    /// Reads the file at `path` in place of `{name}.toml`, which is `kelson.toml` by default, and
    /// fails the load if it is missing. A relative path starts at [`Self::directory`], the current
    /// directory by default.
    /// The file is [YAML](crate#yaml) if `path` ends in `.yaml` or `.yml`, [JSON](crate#json) if
    /// it ends in `.json` and TOML otherwise. YAML and JSON need the feature of that name.
    /// [`Self::format`] names the format in place of the extension.
    ///
    /// A selected profile reads the file next to this one, with the profile before the
    /// extension: `orders.test.toml` for `orders.toml` and `test`. Relative paths in
    /// [`${file:path}` references](crate#referenced-files) start at the folder of `path`.
    ///
    /// This method, [`Self::optional_file`], [`Self::file_text`], [`Self::parsed_file`] and
    /// [`Self::without_files`] each replace what an earlier call of any of them chose.
    pub fn file(mut self, path: impl Into<PathBuf>) -> Self {
        self.file = SettingsFile::At {
            path: path.into(),
            optional: false,
        };

        self
    }

    /// Reads the file at `path` as [`Self::file`] does, but a missing file gives no settings.
    /// The file of a selected profile must still exist.
    pub fn optional_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.file = SettingsFile::At {
            path: path.into(),
            optional: true,
        };

        self
    }

    /// Takes the text that the application read from `path` in place of both files, for a file
    /// that it has to read itself, for example to refuse links or to limit the size. The
    /// extension of `path` names the format, as for [`Self::file`], unless [`Self::format`] does.
    /// Diagnostics name `path` and give line numbers.
    ///
    /// Relative `${file:path}` references start at the folder of `path`, and a relative `path`
    /// starts at [`Self::directory`], as with [`Self::file`]. The load reads neither `path` nor
    /// a profile file. [`Self::parsed_file`] takes settings that the application already parsed.
    pub fn file_text(mut self, path: impl Into<PathBuf>, text: &str) -> Self {
        self.file = SettingsFile::Text {
            path: path.into(),
            text: text.to_owned(),
        };

        self
    }

    /// Takes settings that the application parsed itself in place of both files, for example
    /// from another format. Diagnostics name `origin` as their source and give no line.
    ///
    /// `settings` serializes to a table that nests at most 32 levels, and `None` gives no
    /// settings. A `None` or `null` inside it preserves a table in the defaults. Otherwise,
    /// [`Settings::extract`] reads it as `None` in an `Option` field, even at the top level.
    /// [`Settings::section`] reads an empty section as an empty table.
    /// The load reads no profile file. [`Self::file_text`] takes the text of a file.
    ///
    /// [References](crate#references) in `settings` are replaced, including file references, so
    /// do not pass untrusted text unless [`Self::without_references`] is set.
    pub fn parsed_file(mut self, origin: impl Into<String>, settings: impl Serialize) -> Self {
        self.file = SettingsFile::Parsed(Layer::parsed(origin.into(), settings));

        self
    }

    /// Skips the settings files and all profile selection and validation.
    ///
    /// Repeated calls have the same effect. Later calls to [`Self::directory`] or
    /// [`Self::profile`] leave files disabled, while [`Self::file`] and the other methods that
    /// it lists replace this choice. Environment variables and [references](crate#references)
    /// still work, and relative file paths still start at [`Self::directory`].
    pub fn without_files(mut self) -> Self {
        self.file = SettingsFile::Skipped;

        self
    }

    /// Names the format of the file that [`Self::file`], [`Self::optional_file`] or
    /// [`Self::file_text`] chooses, for a path that does not tell it, such as one without an
    /// extension. [`FileFormat::Yaml`] needs the `yaml` feature and [`FileFormat::Json`] the
    /// `json` feature.
    ///
    /// The load then ignores the extension, so an application that takes several formats calls
    /// this method only for a path whose extension does not name one of them. The file of a
    /// selected profile has the same format. This method can come before or after the one that
    /// chooses the file, and a later choice of another file keeps the format. It does not affect
    /// `{name}.toml`, [`Self::parsed_file`] or [`Self::without_files`].
    pub fn format(mut self, format: FileFormat) -> Self {
        self.format = Some(format);

        self
    }

    /// Replaces the entire process environment for this builder, including substitutions.
    /// The last entry wins for duplicate names. This replaces any earlier call to
    /// [`Self::without_environment`].
    pub fn environment<K, V>(mut self, entries: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<OsString>,
    {
        let pairs = entries
            .into_iter()
            .map(|(key, value)| (key.into(), value.into()));
        self.environment = Some(pairs.collect());

        self
    }

    /// Uses an empty environment, just like passing an empty iterator to [`Self::environment`].
    ///
    /// No variables supply settings or select a profile. References such as `${NAME}` treat
    /// every variable as missing. An explicit [`Self::profile`] still applies.
    /// The last call to this method or [`Self::environment`] wins.
    pub fn without_environment(mut self) -> Self {
        self.environment = Some(Environment::new());

        self
    }

    /// Returns a variable from the environment that [`Self::load`] reads.
    /// This method is outside the public API contract.
    // The framework uses this to resolve log level precedence.
    #[doc(hidden)]
    #[must_use]
    pub fn environment_variable(&self, name: &str) -> Option<OsString> {
        match &self.environment {
            Some(entries) => entries.get(name).cloned(),
            None => env::var_os(name),
        }
    }

    /// Returns the variable that sets a dotted key.
    /// This method is outside the public API contract.
    // The framework uses this to resolve log level precedence.
    #[doc(hidden)]
    #[must_use]
    pub fn setting_variable(&self, key: &str) -> String {
        self.names.setting_variable(key)
    }

    /// Supplies a serializable default at a dotted key such as `shop.max_orders`.
    ///
    /// `None` replaces an earlier default, as described for [`Self::override_value`].
    pub fn default_value(mut self, key: &str, value: impl Serialize) -> Self {
        self.defaults.push(Layer::setting("defaults", key, value));

        self
    }

    /// Sets a dotted key after the environment, for example from a parsed CLI argument.
    ///
    /// Passing `None` replaces any earlier value. Use [`Self::override_option`] to
    /// keep that value when an argument is absent.
    /// [References](crate#references) in the value are replaced,
    /// including file references, so do not pass untrusted text unless
    /// [`Self::without_references`] is set.
    pub fn override_value(mut self, key: &str, value: impl Serialize) -> Self {
        self.overrides.push(Layer::setting("overrides", key, value));

        self
    }

    /// Calls [`Self::override_value`] for `Some(value)` and leaves all settings unchanged
    /// for `None`.
    ///
    /// ```
    /// use kelson_config::Config;
    ///
    /// let port = Some(8080);
    /// let config = Config::new().override_option("server.port", port);
    /// ```
    pub fn override_option(self, key: &str, value: Option<impl Serialize>) -> Self {
        match value {
            Some(value) => self.override_value(key, value),
            None => self,
        }
    }

    /// Keeps `${` as ordinary text in the settings of every layer, so no
    /// [reference](crate#references) is replaced and `$${` stays as written too.
    pub fn without_references(mut self) -> Self {
        self.without_references = true;

        self
    }

    /// Merges all inputs in precedence order, then replaces the
    /// [references](crate#references) in every string. Within defaults and overrides, calls
    /// apply in order.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic for an invalid name or input, an unreadable file, a file or text
    /// that does not parse, a missing selected profile file, a reference that cannot be
    /// replaced, or integers outside `i64::MIN` through `u64::MAX` after merging. Of the
    /// files, only `{name}.toml` and the one given to [`Self::optional_file`] may be missing.
    pub fn load(&self) -> Result<Settings, Diagnostic> {
        source::load(&Inputs {
            names: &self.names,
            directory: &self.directory,
            profile: self.profile.as_deref(),
            file: &self.file,
            format: self.format,
            environment: self.environment.as_ref(),
            defaults: &self.defaults,
            overrides: &self.overrides,
            references: !self.without_references,
        })
        .map(Snapshot::into_settings)
    }

    /// Generates a Draft 7 JSON Schema for the input type `T` with the `schema` feature.
    ///
    /// This uses the type's [`JsonSchema`] implementation without loading any settings.
    /// Keep secrets out of descriptions, examples and defaults that the schema may publish.
    ///
    /// The schema takes [references](crate#references), so an editor does not flag
    /// `port = "${DB_PORT:-5432}"`, unless [`Self::without_references`] is set, which leaves
    /// the schema of `T` as it is. A number or boolean field takes a string that starts with
    /// `${` and ends with `}`, and still rejects text such as `"8080"`. A string with a fixed
    /// set of values, a format, a pattern or a length limit also takes text that holds a
    /// reference. The schema reads no variable or file, so it cannot tell whether the result
    /// fits the field.
    ///
    /// The schema and a load can disagree about a reference in these places:
    ///
    /// - The schema flags one in the tag of an internally or adjacently tagged enum, because a
    ///   reference there would match several variants. An enum with a single variant or with an
    ///   `#[serde(untagged)]` variant is not affected. A field that `extend` fixes to a different
    ///   string `const` in each variant counts as a tag too.
    /// - `extend` or an attribute such as `#[schemars(email)]` can add a limit to a field whose
    ///   type has its own definition, such as a newtype. The schema checks that limit against the
    ///   text of the reference, so it can flag one that a load replaces.
    /// - The schema accepts one that [`Settings::section`] rejects in a number or boolean that
    ///   serde buffers, or whose type reads it with `deserialize_any`. [Numbers and
    ///   booleans](crate#numbers-and-booleans) lists these places.
    ///
    /// Taplo checks one file at a time, so it can flag a required key that another layer
    /// supplies. [`Config::load`] merges the inputs and replaces references.
    /// [`Settings::section`] or [`Settings::extract`] then checks unit syntax and application
    /// validation rules.
    ///
    /// # Example
    ///
    /// Save the JSON next to `kelson.toml` as `kelson.schema.json` and put
    /// `#:schema ./kelson.schema.json` on the first line of `kelson.toml`.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use kelson_config::{Config, schemars::JsonSchema, serde::Deserialize, validator::Validate};
    ///
    /// #[derive(JsonSchema)]
    /// #[schemars(crate = "kelson_config::schemars")]
    /// pub struct FileConfig {
    ///     pub api: Api,
    /// }
    ///
    /// #[derive(Deserialize, Validate, JsonSchema)]
    /// #[serde(crate = "kelson_config::serde")]
    /// #[validate(crate = "kelson_config::validator")]
    /// #[schemars(crate = "kelson_config::schemars")]
    /// pub struct Api {
    ///     #[serde(deserialize_with = "kelson_config::deserialize_duration")]
    ///     #[schemars(with = "String")]
    ///     pub timeout: Duration,
    /// }
    ///
    /// fn main() {
    ///     let schema = Config::new().schema::<FileConfig>();
    ///     let json = schema.to_value().to_string();
    ///     assert!(json.contains("timeout"));
    /// }
    /// ```
    #[cfg(feature = "schema")]
    #[must_use]
    pub fn schema<T: JsonSchema>(&self) -> Schema {
        let mut settings = SchemaSettings::draft07();
        if !self.without_references {
            settings = settings.with_transform(schema::accept_references);
        }

        settings.into_generator().into_root_schema_for::<T>()
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config").finish_non_exhaustive()
    }
}
