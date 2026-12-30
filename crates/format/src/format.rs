use std::{ffi::OsStr, path::Path};

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{DeserializeOwned, Error as _},
};

#[cfg(feature = "yaml")]
use crate::yaml;
use crate::{Error, error};

/// A text format enabled at compile time.
///
/// Serde stores the format as the string from [`extension`](Self::extension), such as `"yaml"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Format {
    /// JSON.
    #[cfg(feature = "json")]
    Json,

    /// TOML.
    #[cfg(feature = "toml")]
    Toml,

    /// YAML.
    #[cfg(feature = "yaml")]
    Yaml,
}

impl Format {
    /// Looks up an extension without its dot, ignoring ASCII case.
    ///
    /// Both `yaml` and `yml` select YAML. Returns `None` for an unknown or disabled format.
    pub fn from_extension(extension: impl AsRef<OsStr>) -> Option<Self> {
        Self::lookup(extension.as_ref()).ok()
    }

    /// Chooses a format by the last extension of a path without opening the file.
    ///
    /// # Errors
    ///
    /// Returns an error if the extension is missing, unknown or needs a disabled feature.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, Error> {
        let extension = path
            .as_ref()
            .extension()
            .ok_or_else(|| error::new("format", "missing file extension"))?;

        Self::lookup(extension).map_err(|reason| error::new("format", reason))
    }

    fn lookup(extension: &OsStr) -> Result<Self, &'static str> {
        if extension.eq_ignore_ascii_case("json") {
            #[cfg(feature = "json")]
            return Ok(Self::Json);
            #[cfg(not(feature = "json"))]
            return Err("enable the json feature of kelson-format");
        }

        if extension.eq_ignore_ascii_case("toml") {
            #[cfg(feature = "toml")]
            return Ok(Self::Toml);
            #[cfg(not(feature = "toml"))]
            return Err("enable the toml feature of kelson-format");
        }

        if extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml") {
            #[cfg(feature = "yaml")]
            return Ok(Self::Yaml);
            #[cfg(not(feature = "yaml"))]
            return Err("enable the yaml feature of kelson-format");
        }

        Err("unknown file extension")
    }

    /// Returns the lowercase extension for a new file, without a dot.
    pub fn extension(self) -> &'static str {
        match self {
            #[cfg(feature = "json")]
            Self::Json => "json",
            #[cfg(feature = "toml")]
            Self::Toml => "toml",
            #[cfg(feature = "yaml")]
            Self::Yaml => "yaml",
        }
    }

    /// Reads a value from text or bytes.
    ///
    /// # Errors
    ///
    /// Returns an error if the document is invalid, exceeds a reader limit or does not fit `T`.
    pub fn decode<T: DeserializeOwned>(self, input: impl AsRef<[u8]>) -> Result<T, Error> {
        match (self, input.as_ref()) {
            #[cfg(feature = "json")]
            (Self::Json, input) => serde_json::from_slice(input).map_err(|e| error::json(input, e)),
            #[cfg(feature = "toml")]
            (Self::Toml, input) => toml::from_slice(input).map_err(|e| error::toml(input, e)),
            #[cfg(feature = "yaml")]
            (Self::Yaml, input) => yaml::from_slice(input),
        }
    }

    /// Writes a value as text.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization fails, for example on a top-level list in TOML.
    /// Some values [change without an error](crate#format-limits).
    pub fn encode<T: Serialize + ?Sized>(self, value: &T) -> Result<String, Error> {
        match (self, value) {
            #[cfg(feature = "json")]
            (Self::Json, value) => serde_json::to_string(value).map_err(|e| error::new("JSON", e)),
            #[cfg(feature = "toml")]
            (Self::Toml, value) => toml::to_string(value).map_err(|e| error::new("TOML", e)),
            #[cfg(feature = "yaml")]
            (Self::Yaml, value) => yaml::to_string(value),
        }
    }
}

// A derived implementation could store the position of the variant, which depends on the features.
impl Serialize for Format {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.extension())
    }
}

impl<'de> Deserialize<'de> for Format {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;

        Self::lookup(OsStr::new(&name))
            .ok()
            .filter(|format| format.extension() == name)
            .ok_or_else(|| D::Error::custom("unknown or disabled text format"))
    }
}
