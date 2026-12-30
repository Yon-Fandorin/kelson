#![cfg_attr(doctest, doc = include_str!("../README.md"))]
#![cfg_attr(docsrs, feature(doc_cfg))]

//! A nonempty string that hides its value in `Debug` output.
//!
//! ## Features
//!
//! No features are enabled by default.
//!
//! | Feature | What it adds |
//! | --- | --- |
//! | `serde` | Reads a [`SecretString`] from a format such as TOML, JSON or YAML |
//! | `schemars` | A JSON Schema that describes a string |

#[cfg(feature = "serde")]
mod deserialize;

mod secret;

pub use secret::{EmptySecret, SecretString};

// `kelson-config` compares these in its decoder.
#[cfg(feature = "serde")]
#[doc(hidden)]
pub mod __private {
    pub use crate::deserialize::{EMPTY, NEWTYPE};
}
