#![cfg_attr(docsrs, feature(doc_cfg))]

//! Read and write JSON, TOML and YAML with Serde.
//!
//! Choose a [`Format`] at run time from a path or extension. The caller handles file I/O.
//! [`Format::decode`] accepts text or bytes and returns an owned value. [`Format::encode`]
//! returns a `String`. Call `into_bytes()` on it if you need bytes.
//!
//! ```
//! # #[cfg(feature = "json")]
//! # {
//! use kelson_format::Format;
//!
//! let format = Format::from_path("scores.JSON")?;
//! let scores: Vec<u32> = format.decode("[5, 8]")?;
//!
//! assert_eq!(format.encode(&scores)?, "[5,8]");
//! # }
//! # Ok::<(), kelson_format::Error>(())
//! ```
//!
//! [`Error`] reports the format, the reason and any line and column the parser supplies.
//! The message may include a value, key or tag from the input.
//!
//! ## Format limits
//!
//! | Value | JSON | TOML | YAML |
//! | --- | --- | --- | --- |
//! | Top-level list or string | Yes | Write error | Yes |
//! | `None` in a list | Yes | Write error | Yes |
//! | `None` as a map value | Yes | Omits the key without an error | Yes |
//! | Infinity or NaN in `Option<f64>` | Writes `null`, which reads back as `None` | Yes | Yes, but untagged enums and `serde_json::Value` reject these numbers on read |
//! | Compound map key such as a tuple | Write error | Write error | Yes |
//! | Integer outside `i64` and `u64` read into `serde_json::Value` or an untagged enum | Becomes a float | Read error | Read error |
//! | Nested lists read into `serde_json::Value` | 127 | 80 | 64 |
//!
//! To change formats, decode into the struct the application reads. Passing a TOML date
//! through `serde_json::Value` can turn it into a map with an internal key. If values must
//! survive a round trip, decode the output and compare it with the original before saving.
//!
//! If any dependency enables `serde_json/arbitrary_precision`, numbers in a `serde_json::Value`
//! become maps in TOML and YAML, and untagged enums cannot read JSON floats.
//!
//! ## YAML
//!
//! `Format::Yaml` and the `yaml` functions use the same rules. They accept one document
//! with an optional empty `---` on the last line. They ignore comments.
//!
//! - Plain `yes` and `no` are strings. A `bool` field rejects them. Use `true` or `false`.
//! - Numeric fields reject quoted numbers such as `"8080"`.
//! - Decimal integers with leading zeros such as `0755` stay strings.
//! - An enum accepts its variant as a key or a tag: `circle: 2` or `!circle 2`.
//! - Most other unknown tags on a value are ignored: `!vault x` in a `String` field reads as `x`.
//!   In a flattened field or an untagged or internally tagged enum, `!x 3` becomes a map with the
//!   key `x`.
//! - The `<<` key merges entries from other mappings into the current mapping.
//!
//! Empty input and comments alone give `None` for `Option<T>`, an empty list or map,
//! or a struct with its defaults if every field can be omitted.
//!
//! Aliases can replay up to 100,000 parser events. Scalar data after expansion can
//! total up to the input length plus 16 MiB. Nested anchors have similar limits.
//!
//! Set an input size limit before you read untrusted YAML. Tags nested around a list in a
//! flattened field or a recursive enum copy the list at each level, so 1 MB of input can use
//! over 1 GB of memory.
//!
//! ## Features
//!
//! `json`, `toml` and `yaml` are on by default. Each enables its variant of [`Format`].
//! `json` enables `serde_json/float_roundtrip` to preserve finite floats on a round trip.
//! `yaml` also enables the `yaml` module, whose readers can borrow from the input.
//! To select individual formats, set `default-features = false` and list the features you need.

#![cfg_attr(all(doctest, feature = "toml", feature = "yaml"), doc = include_str!("../README.md"))]

mod error;
mod format;
#[cfg(feature = "yaml")]
pub mod yaml;

pub use serde;

pub use self::{error::Error, format::Format};
