#![cfg_attr(docsrs, feature(doc_cfg))]

//! Loads settings from files and environment variables. Read one section at a time with
//! [`Settings::section`] or validate all settings together with [`Settings::extract`].
//!
//! Add `kelson-config = "0.1"` to your dependencies. The optional `yaml` and `json`
//! features read YAML and JSON files. The `schema` feature generates JSON Schema.
//!
//! ```
//! use kelson_config::{Config, serde::Deserialize, validator::Validate};
//!
//! #[derive(Deserialize, Validate)]
//! #[serde(crate = "kelson_config::serde")]
//! #[validate(crate = "kelson_config::validator")]
//! struct ShopConfig {
//!     #[validate(range(min = 1))]
//!     max_orders: u16,
//! }
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let settings = Config::new()
//!         .without_files()
//!         .default_value("shop.max_orders", 10)
//!         .environment([("KELSON__SHOP__MAX_ORDERS", "50")])
//!         .load()?;
//!
//!     let shop = settings.section::<ShopConfig>("shop")?;
//!     assert_eq!(shop.value.max_orders, 50);
//!     assert!(shop.warnings.is_empty());
//!
//!     Ok(())
//! }
//! ```
//!
//! By default, [`Config::load`] reads the current directory and the process environment.
//! The example skips files and supplies its own environment.
//!
//! # Precedence
//!
//! Later inputs replace earlier values. Tables merge recursively and arrays replace
//! earlier arrays in full. Use tables for named structs. An externally tagged enum
//! table must contain exactly one variant after merging.
//!
//! 1. [`Config::default_value`]
//! 2. `kelson.toml`, if present
//! 3. `kelson.{profile}.toml`, required when a profile is selected
//! 4. Variables prefixed with `KELSON__`
//! 5. [`Config::override_value`] or [`Config::override_option`]
//!
//! [`Config::name`] puts the application's name in place of `kelson` in these files and
//! variables, so that `orders` reads `orders.toml` and `ORDERS__` variables.
//!
//! A missing directory counts as a missing base file. A missing selected profile
//! or a file that does not parse fails the load even if you override every key.
//!
//! # Profiles and environment variables
//!
//! [`Config::profile`] takes precedence over `KELSON_PROFILE`, or the profile variable of
//! your [`Config::name`]. A profile is a nonempty sequence of ASCII letters, digits,
//! underscores and hyphens.
//!
//! Environment names are case sensitive. Use uppercase ASCII letters, digits and
//! underscores after the prefix. Double underscores separate lowercase key components.
//! For example, `KELSON__LISTEN__HTTP` sets `listen.http`. Each variable sets a single
//! leaf. A variable and its descendant cannot both be set. Dotted builder keys and
//! environment paths accept up to 32 nonempty components.
//! A non-Unicode name starting with `KELSON__`, or the prefix of your name, fails the load.
//! The diagnostic shows only the prefix. Unrelated non-Unicode names are ignored.
//!
//! The field type determines how to read an unquoted variable.
//! A `String` or [`SecretString`] field keeps text such as `0012` or `true` as written,
//! and a number or `bool` field parses it as it does a
//! [reference](#numbers-and-booleans). That section also lists where serde does not know the
//! type of the field. There a signed 64-bit decimal integer is a number, `true` and `false`
//! are booleans and other values are strings.
//!
//! Kelson parses TOML double quotes in a setting variable before expanding references.
//! For example, `"123"` stays a string, but `"${PORT}"` can supply a number.
//! [`Config::without_references`] disables expansion and leaves quote parsing in place.
//!
//! # Other settings files
//!
//! Each of these methods puts something else in place of `kelson.toml` and
//! `kelson.{profile}.toml`, and the last one called wins.
//!
//! | Method | What it reads |
//! | --- | --- |
//! | [`Config::file`] | The file at a path, which must exist |
//! | [`Config::optional_file`] | The file at a path, if it exists |
//! | [`Config::file_text`] | Text that the application read from a path |
//! | [`Config::parsed_file`] | Settings that the application parsed |
//! | [`Config::without_files`] | Nothing |
//!
//! With `file` and `optional_file`, a selected profile reads the file next to the path, such
//! as `orders.test.toml` for `orders.toml`. The other methods read no profile file. A relative
//! path given to `file`, `optional_file` or `file_text` starts at [`Config::directory`].
//!
//! A `None` or `null` in `parsed_file` preserves a table in the defaults. Otherwise, an
//! `Option` field reads it as `None` at any depth. [`Settings::section`] reads an empty
//! section as an empty table.
//!
//! Files are read as they are, with links followed and no size limit. An application that
//! needs other rules reads the file itself and passes the text to `file_text`.
//!
//! Use [`Config::without_files`] to skip both files and profile selection.
//! Environment variables still supply settings and substitutions. To merge only
//! defaults and overrides, also call [`Config::without_environment`].
//! A `${NAME}` without a default then fails the load. `${file:path}` references
//! still read their files.
//!
//! # Limits
//!
//! Use a directory you control and keep the settings files stable during a load. Each must be
//! valid UTF-8, in TOML, [YAML](#yaml) or [JSON](#json). In a file, each setting can be up to 32
//! levels deep, counting table keys and array levels. Use shallow values for programmatic inputs
//! too. Integers in a TOML file must fit in `i64`. Floating-point numbers use `f64`. TOML
//! dates and times become strings in the parser's normalized format. After merging,
//! [`Config::load`] checks values stored as integers, including defaults and overrides inside
//! arrays and tables. An integer below `i64::MIN` or above `u64::MAX` produces a diagnostic
//! with the source and key. Quote large identifiers in YAML because the parser can read
//! them as floating-point numbers and lose precision.
//!
//! With `serde_json/arbitrary_precision` enabled, by your application or any dependency, a
//! number in a `serde_json::Value` passed to [`Config::parsed_file`],
//! [`Config::default_value`] or [`Config::override_value`] merges as a map. A numeric field
//! then fails with `wrong type`.
//!
//! # YAML
//!
//! With the optional `yaml` feature, a path that ends in `.yaml` or `.yml` names a YAML file,
//! for [`Config::file`], [`Config::optional_file`] and [`Config::file_text`], and its profile
//! file keeps the extension. [`Config::format`] names the format in place of the extension, which
//! a YAML file without an extension needs. Without the feature, text that is YAML by its
//! extension or by `format` fails the load. `load` never looks for `kelson.yaml` by itself.
//!
//! A file holds one mapping, in one document. `no` and `on` are text, as in YAML 1.2, and so
//! is an integer with a leading zero, such as `0755`.
//!
//! An empty value such as `port:` or `~` preserves a lower layer's table and replaces any
//! other value. If no lower layer sets a `tls` table, [`Settings::extract`] reads `tls: ~`
//! as `None` for an `Option<Tls>` field. [`Settings::section`] reads it as an empty table.
//! A struct field inside a `flatten` field rejects an empty section, so write `shop: {}`
//! there.
//!
//! Anchors, aliases and merge keys work, and a diagnostic of a key that they bring in gives the
//! line of the anchored text. Where one mapping writes `<<` twice, the first wins, so merge
//! several with `<<: [*a, *b]`. A file can hold up to 100,000 keys, values, lists and mappings
//! and 16 MiB of text in keys and values, where an alias counts as all that it stands for.
//!
//! These fail the load, because each would change or drop a value without saying so:
//!
//! - a key given twice, such as `1` and `'1'`,
//! - a tag other than `!`, `!!str`, `!!int`, `!!float`, `!!bool`, `!!null`, `!!seq`, `!!map`,
//!   `!!binary` and `!!merge` on `<<`, such as `!vault`,
//! - a number too large for `f64`, such as `1e999`,
//! - a second document that is not empty,
//! - a key without the space after its colon, such as `{port:80}`, which YAML reads as a key named
//!   `port:80`.
//!
//! Braces and brackets have a meaning in YAML, so quote a reference inside them, as in
//! `{port: '${PORT}'}`.
//!
//! # JSON
//!
//! With the optional `json` feature, a path that ends in `.json` names a JSON file, for the same
//! methods as a YAML one, and [`Config::format`] names it for any other path. Without the
//! feature, text that is JSON by its extension or by `format` fails the load. A load looks for
//! `kelson.toml` on its own, never for a JSON file.
//!
//! A file holds one object, without comments or trailing commas. `null` works as an empty value
//! in [YAML](#yaml) does. A key given twice, a number too large for `f64` and an integer outside
//! `i64` and `u64` fail the load.
//!
//! # References
//!
//! After merging, [`Config::load`] replaces the references in every remaining
//! string, including strings in sections you never read. A reference can be the
//! whole string or part of it, and a string can hold several. An application whose settings
//! hold text such as prompts or command lines, where `${` must stay, turns references off
//! with [`Config::without_references`].
//!
//! | Reference | Replaced with |
//! | --- | --- |
//! | `${NAME}` | The environment variable, which must be set. It can be empty. |
//! | `${NAME:-default}` | The variable, or `default` if it is missing or empty. |
//! | `${NAME:?message}` | The variable. If it is missing or empty, the load fails with `message`. |
//! | `${file:path}` | The [contents of the file](#referenced-files). |
//!
//! Variable names are ASCII letters, digits and underscores. Replacement text stays
//! literal. For example, `password = "${DB_PASSWORD}"` keeps any quotes and references
//! in `DB_PASSWORD` intact. A string that a later layer replaces is never expanded.
//! Any other form, such as `${NAME-x}` or `${env:NAME}`, fails the load. A value
//! placed inside a URL must already be percent-encoded.
//!
//! `file` is not a variable name, so `${file}`, `${file:-x}` and `${file:?x}` fail
//! the load. A file reference takes no default or message either: `:-` or `:?`
//! written in its path, outside an inner reference, fails the load. A path that a
//! variable holds can contain them, as in `${file:${DB_PASSWORD_PATH}}`.
//!
//! A reference that gives empty text still sets its key. With `${VALUE:-}` and no
//! `VALUE`, an `Option<String>` field is `Some` of an empty string, an
//! `Option<SecretString>` field fails with `empty secret` and an `Option<u16>` field
//! fails with `wrong type`.
//!
//! This example uses `tempfile = "3"` to create a temporary directory for the password file.
//!
//! ```
//! use kelson_config::{Config, SecretString, serde::Deserialize, validator::Validate};
//!
//! #[derive(Deserialize, Validate)]
//! #[serde(crate = "kelson_config::serde")]
//! #[validate(crate = "kelson_config::validator")]
//! struct Database {
//!     url: SecretString,
//!     port: u16,
//! }
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let dir = tempfile::tempdir()?;
//!     std::fs::write(dir.path().join("db_password"), "s3cret\n")?;
//!     let url = "postgres://app:${file:db_password}@${DB_HOST:-localhost}/shop";
//!     let settings = Config::new()
//!         .directory(dir.path())
//!         .default_value("db.url", url)
//!         .default_value("db.port", "${DB_PORT:-5432}")
//!         .without_environment()
//!         .load()?;
//!
//!     let db = settings.section::<Database>("db")?.value;
//!     assert_eq!(db.url.expose_secret(), "postgres://app:s3cret@localhost/shop");
//!     assert_eq!(db.port, 5432);
//!
//!     Ok(())
//! }
//! ```
//!
//! ## Nesting and braces
//!
//! A default and a file path can hold references, up to 32 deep, as in
//! `${HOST:-${FALLBACK_HOST:-localhost}}` or `${file:${SECRETS_DIR}/db}`. A default
//! that is not used reads no variable or file, but a mistake in its form still
//! fails the load.
//!
//! The `}` that ends a reference is found by pairing every `{` and `}` after its
//! `${`. A default can therefore hold paired braces, such as `{}` or `$${NAME}`. A
//! lone `}` ends the reference early, and a lone `{` leaves it unterminated. Put
//! such text in a variable or a file.
//!
//! ## Required variables
//!
//! The error for a `${NAME:?message}` reference shows the message, which
//! [`Diagnostic::message`] also holds:
//!
//! ```text
//! kelson.toml:2 (db.password): required environment variable is missing or empty: set DB_PASSWORD
//! ```
//!
//! The message is not expanded, so a variable or file cannot reach a log through
//! it, and a reference inside it fails the load. Do not write secrets in the message
//! itself. Control characters in it are written as escapes, and `${NAME:?}` shows
//! only the reason.
//!
//! ## Numbers and booleans
//!
//! A string that is one reference, with nothing before or after it, also decodes
//! into an integer, floating-point or `bool` field, and so does the value of a
//! [variable](#profiles-and-environment-variables) such as `KELSON__SHOP__RATIO=0.5`. The field's
//! type decides how the text is read: `"${PORT:-8080}"` becomes a number for a `u16`
//! field, while a `String` field keeps a value such as `0012` as written. A string such
//! as `"8080"` in a file or a builder value, or one such as `"80${SUFFIX}"`, fails with
//! `wrong type` in a number or `bool` field. Integers are decimal with an optional sign,
//! floating-point numbers follow Rust's `f64` parser and booleans are `true` or `false`. Kelson
//! rejects a number too large for `f64`, such as `1e999`, which that parser would read as
//! infinity. It also rejects an integer outside `i64::MIN` through `u64::MAX`, even
//! for a `u128` or `i128` field.
//!
//! This needs the field's type during decoding. Serde buffers input before it knows
//! the type for `#[serde(flatten)]`, untagged enums and internally tagged enums, so
//! a reference stays a string there. In an adjacently tagged enum, it also stays a
//! string when the content key comes before the tag key in byte order, as `data`
//! does before `kind`. A type that reads with `deserialize_any`, such as
//! `serde_json::Number`, asks for no particular type, so a reference stays a string
//! there too. In these places the value of a variable is an integer, a boolean or a
//! string.
//!
//! ## Literal `${`
//!
//! To write a literal `${`, double the dollar sign. `$${NAME}` becomes the text
//! `${NAME}`, whether or not `NAME` is set. In a run of `$` right before `{`, each
//! pair stands for one `$`, so `$$${NAME}` is a `$` followed by the value of `NAME`,
//! and `$$$${NAME}` is the text `$${NAME}`. Dollar signs anywhere else stay as
//! written, including `$$`.
//!
//! # Referenced files
//!
//! [`Config::load`] reads the file of each `${file:path}` reference, so a missing
//! file fails the load even in a section you never read. A relative path starts at the
//! folder of the file that [`Config::file`], [`Config::optional_file`] or
//! [`Config::file_text`] names, and otherwise at [`Config::directory`], the current
//! directory by default. That holds in every layer, including variables and builder inputs,
//! and with [`Config::without_files`]. One load reads each path, as written,
//! once. Call `load` again to reread files. Files can change while a load reads them, for example
//! when Kubernetes updates a Secret, and two of them can then come from different
//! versions. Keep values that must match in one file.
//!
//! The file must be a regular file of UTF-8 text, at most 1 MiB. One trailing `\n`
//! or `\r\n` is removed, and an empty result fails. A byte order mark is not
//! removed, so it becomes the first character of the value. Windows PowerShell 5.1
//! writes one with `Set-Content -Encoding UTF8`. Links are followed.
//!
//! Kelson does not check who owns a file or who can read it, so mounted Docker and
//! Kubernetes secrets work as they are. Protect the files you create yourself, for
//! example with mode `0400` or `0600`.
//!
//! A reference in any setting string can read any file that the process can read.
//! Give control over settings only to trusted people and inputs, and do not pass
//! untrusted text to [`Config::default_value`], [`Config::override_value`],
//! [`Config::override_option`], [`Config::parsed_file`] or [`Config::file_text`].
//!
//! On Windows, write a path in a TOML literal string, such as
//! `'${file:C:\secrets\db_password}'`, so the backslashes stay as written.
//!
//! # Durations and byte sizes
//!
//! Use [`deserialize_duration`] or [`deserialize_byte_size`] on individual fields.
//! [`Settings::section`] converts the final string after merging and
//! [references](#references).
//! Other string fields keep their text.
//!
//! ```
//! use std::time::Duration;
//!
//! use kelson_config::{Config, serde::Deserialize, validator::Validate};
//!
//! #[derive(Deserialize, Validate)]
//! #[serde(crate = "kelson_config::serde")]
//! #[validate(crate = "kelson_config::validator")]
//! struct Limits {
//!     #[serde(deserialize_with = "kelson_config::deserialize_duration")]
//!     timeout: Duration,
//!     #[serde(deserialize_with = "kelson_config::deserialize_byte_size")]
//!     max_payload: u64,
//! }
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let settings = Config::new()
//!         .without_files()
//!         .default_value("limits.timeout", "30s")
//!         .environment([("KELSON__LIMITS__MAX_PAYLOAD", "2MiB")])
//!         .load()?;
//!
//!     let limits = settings.section::<Limits>("limits")?.value;
//!     assert_eq!(limits.timeout, Duration::from_secs(30));
//!     assert_eq!(limits.max_payload, 2_097_152);
//!
//!     Ok(())
//! }
//! ```
//!
//! Use a case-sensitive suffix with no spaces. Quote values in TOML. For example,
//! `timeout = "500ms"` is valid. A bare TOML number fails with a type error. For a
//! malformed string, check the digits and suffix. For an out-of-range value,
//! reduce the duration or byte count.
//!
//! # Secret strings
//!
//! This crate re-exports [`SecretString`] and [`EmptySecret`] from `kelson-secret`.
//! Declare a [`SecretString`] field to hide its value in derived `Debug` output.
//! Call [`SecretString::expose_secret`] only where the application needs plaintext.
//! It takes its text like any string, usually from a reference such as
//! `"${DB_PASSWORD}"` or `"${file:/run/secrets/db_password}"`. An empty string
//! fails.
//!
//! ```
//! use kelson_config::{Config, SecretString, serde::Deserialize, validator::Validate};
//!
//! #[derive(Debug, Deserialize, Validate)]
//! #[serde(crate = "kelson_config::serde")]
//! #[validate(crate = "kelson_config::validator")]
//! struct Database {
//!     password: SecretString,
//! }
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let settings = Config::new()
//!         .without_files()
//!         .default_value("db.password", "${DB_PASSWORD}")
//!         .environment([("DB_PASSWORD", "example")])
//!         .load()?;
//!
//!     let db = settings.section::<Database>("db")?.value;
//!     assert_eq!(db.password.expose_secret(), "example");
//!     assert!(!format!("{db:?}").contains("example"));
//!
//!     Ok(())
//! }
//! ```
//!
//! ## Limits of redaction
//!
//! Only `SecretString` fields are hidden. A secret decoded into a `String`, including
//! by an untagged enum variant that accepts one, shows in that value's `Debug`
//! output. The environment and the loaded settings keep the plaintext, and redaction
//! does not erase it. For custom validation, implement [`validator::Validate`]
//! without adding the value to error parameters. Rules that require `Serialize`
//! cannot be applied to [`SecretString`].
//!
//! # JSON Schema
//!
//! Enable the optional `schema` feature to generate a schema for Taplo with
//! `Config::new().schema::<T>()`. Derive `kelson_config::schemars::JsonSchema` on the
//! type that describes the whole file, which [`Settings::extract`] can read too, and on
//! each section type. When using only the re-export, add
//! `#[schemars(crate = "kelson_config::schemars")]` below the derive on each of those
//! types. For fields that use
//! [`deserialize_duration`] or [`deserialize_byte_size`], add `#[schemars(with = "String")]`
//! so the editor expects a quoted value. The schema also accepts
//! [references](#references) in place of numbers, booleans and restricted strings, unless
//! the builder has `without_references`. `Config::schema`, shown on docs.rs, has the
//! example and the exceptions.
//!
//! # Diagnostics
//!
//! [`Settings::extract`] warns about unknown keys in ordinary named structs. Use
//! [`Settings::unknown_sections`] to check a fixed list of top-level names and
//! [`Settings::diagnostic`] to report errors found after decoding.
//!
//! A diagnostic for a key from a single TOML, YAML or JSON file includes its line number,
//! as in `kelson.toml:3 (web.port): wrong type`. If a required key is missing during
//! decoding, the error points to the enclosing table when one file supplied it. For a
//! top-level key, that table is all the settings, and a TOML file gives no line for it.
//! See [`Diagnostic::origin`] and [`Diagnostic::line`].
//!
//! Check [`Section::warnings`] for keys that no field takes, such as a misspelled one.
//! Unrequested sections, maps and types that buffer input internally (such as
//! `flatten` and untagged enums) can consume keys without warning. Buffered inputs
//! can also report a decoding error at the enclosing key. A key missing from a table
//! inside them is then reported as if it belonged to the enclosing table.
//!
//! Validation paths follow Rust field names and the iteration order of the validated
//! type. For sets and heaps, use [`Diagnostic::collection`] to find the input array.
//! Validate a `Vec` before converting to a set if you need the original indices.
//! Correct the input and call [`Config::load`] again. Existing snapshots stay unchanged.
//!
//! [`Diagnostic::message`] includes the first failed rule's `message = "..."` or
//! [`validator::ValidationError::with_message`] text. A failure inside a map has no message.
//! Keep values out of these messages because logs and on-screen errors can show them.
//!
//! Validator 0.21 stores rejected values and range bounds as JSON parameters.
//! Keep those integers between `i64::MIN` and `u64::MAX` to avoid a panic.
//! The input check cannot cover bounds in validation rules or values created
//! by custom deserializers and Serde defaults.
//!
//! In validator 0.21, an inclusive `range` check can accept `NaN` because both
//! `value < min` and `value > max` are false. If your application requires finite
//! values, add an explicit check alongside the range rule.
//!
//! ```
//! use kelson_config::validator::{Validate, ValidationError};
//!
//! #[derive(Validate)]
//! #[validate(crate = "kelson_config::validator")]
//! struct RatioConfig {
//!     #[validate(range(min = 0.0, max = 1.0), custom(function = "finite"))]
//!     ratio: f64,
//! }
//!
//! fn finite(value: f64) -> Result<(), ValidationError> {
//!     if value.is_finite() {
//!         Ok(())
//!     } else {
//!         Err(ValidationError::new("finite"))
//!     }
//! }
//!
//! fn main() {
//!     assert!(RatioConfig { ratio: 0.5 }.validate().is_ok());
//!     assert!(RatioConfig { ratio: f64::NAN }.validate().is_err());
//!     assert!(RatioConfig { ratio: 2.0 }.validate().is_err());
//! }
//! ```
//!
//! Keep secrets out of key names, paths, profile names and `:?` messages. Diagnostics
//! identify inputs by name and never show a referenced file's path or contents. This
//! crate does not log values, and its debug output omits the application's data. The
//! application controls how it formats [`Section::value`].

// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod config;
mod decode;
mod diagnostic;
#[cfg(feature = "schema")]
mod schema;
mod settings;
mod source;
mod units;
mod validation;

#[doc(inline)]
pub use kelson_secret::EmptySecret;
/// Use `kelson_config::SecretString` in the examples below without adding a dependency on
/// `kelson-secret`. See [secret strings](crate#secret-strings) for how to supply a secret
/// and what stays visible.
#[doc(inline)]
pub use kelson_secret::SecretString;
#[cfg(feature = "schema")]
pub use schemars;
pub use serde;
pub use validator;

pub use self::{
    config::Config,
    diagnostic::Diagnostic,
    settings::{Section, Settings},
    source::FileFormat,
    units::{deserialize_byte_size, deserialize_duration},
};
