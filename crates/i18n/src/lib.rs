#![cfg_attr(docsrs, feature(doc_cfg))]

//! Choose one of the languages an application supports, with [`Languages`], and translate its
//! texts with `texts!`.
//!
//! ```
//! use kelson_i18n::Languages;
//!
//! // The first language is the default.
//! let languages = Languages::new(["en", "ko"])?;
//!
//! // A request names languages in its `Accept-Language` header.
//! assert_eq!(languages.for_header("ko-KR, en;q=0.8").as_str(), "ko");
//! // A user's saved choice is one tag.
//! assert_eq!(languages.for_tag("ko").as_str(), "ko");
//! // Nothing supported means the default.
//! assert_eq!(languages.for_tag("fr").as_str(), "en");
//! # Ok::<(), kelson_i18n::InvalidLanguage>(())
//! ```
//!
//! In a terminal, [`Languages::for_terminal`] reads the user's locale variables.
//!
//! # Texts
//!
//! The `texts` feature, which is on by default, has `texts!`, `t!` and `t_parts!`. `texts!` reads
//! the [Fluent](https://projectfluent.org) files of each language while the crate compiles and
//! generates an enum `Text` with one variant for each message outside `errors.ftl`. A missing
//! translation, name or value is a compile error. `t!` renders one of them with its values, and
//! `t_parts!` returns it in parts, for a screen that styles the values.
//!
//! Without default features the crate chooses a language and has [`Catalog`], which looks up
//! translations by key, as renderers of errors do. It still uses the standard library.
//!
//! # Requests
//!
//! `kelson-http` holds the language of each request in a [`RequestLanguage`]. The `axum` feature
//! makes it and [`Language`] arguments of axum handlers. It also provides
//! `Languages::for_headers` for code that runs before the router.

// Run the package README examples, which translate texts.
#![cfg_attr(all(doctest, feature = "texts"), doc = include_str!("../README.md"))]

#[doc(hidden)]
pub mod __private;
mod catalog;
mod extensions;
#[cfg(feature = "axum")]
mod extract;
mod header;
mod invalid_language;
mod language;
mod languages;
mod locale;
mod matching;
mod request;
mod sources;
mod store;
mod tag;
mod terminal;
#[cfg(feature = "texts")]
mod texts;

#[cfg(feature = "axum")]
pub use axum;
#[cfg(feature = "texts")]
#[doc(hidden)]
pub use kelson_macros::texts as __texts;

#[cfg(feature = "texts")]
pub use self::texts::{Localize, Part, Texts};
pub use self::{
    catalog::{Catalog, Value},
    invalid_language::InvalidLanguage,
    language::Language,
    languages::Languages,
    request::RequestLanguage,
};
