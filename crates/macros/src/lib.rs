#![cfg_attr(docsrs, feature(doc_cfg))]

//! Procedural macros for kelson errors, translations and messages.

mod derive;
mod message;
mod register_error;
#[cfg(feature = "i18n")]
mod texts;

use proc_macro::TokenStream;
use syn::{DeriveInput, ItemImpl, parse_macro_input};

/// Derives `Display`, `std::error::Error`, and `kelson_error::CodedError`.
///
/// Put `#[error(NotFound, "order {id} not found")]` on a variant with an `id` field.
/// The kind supplies the HTTP status and retry defaults. Override them with `status = 410`
/// or `retry = never`. Set `code = "order.missing"` to keep a code stable across renames.
///
/// The message doubles as log text. Set `message = ".."` for separate public text and
/// `help = ".."` for a suggested fix. On public errors, eligible named fields become translation
/// arguments even when the public message omits them. Use `#[error(skip)]` to exclude a field from
/// the arguments. Public messages and help cannot refer to skipped fields.
/// Use numeric literals for width and precision, as in `{price:>8.2}`.
///
/// Mark a cause with `#[source]` or use `#[from]` on a sole field to also generate `From`.
/// A single-field `#[error(transparent)]` variant forwards the inner coded error's metadata.
///
/// A cause can be an `Option<T>`, and the error has no source when it is `None`. `#[from]` on it
/// generates `From<T>`, and a wrapping helper takes `T`. A `transparent` field cannot be an
/// `Option`. The derive recognizes `Option<T>`, `std::option::Option<T>`, and
/// `core::option::Option<T>` as written, so an alias of them does not compile.
///
/// Each variant that is not `transparent` gets a code constant, such as `OrderError::NOT_FOUND`,
/// and a struct gets `CODE`. A variant with a source and other fields also gets a wrapping
/// helper. On an enum, `#[error(prefix = "orders")]` changes the prefix of the codes and
/// `#[error(helpers = false)]` turns the helpers off. Mark a `Violations` field with
/// `#[error(violations)]` to supply field errors, and a `Duration` field with
/// `#[error(retry_after)]` to supply a retry hint. The
/// [documentation of `kelson-error`](https://docs.rs/kelson-error) has the details.
#[proc_macro_derive(Error, attributes(error, source, from))]
pub fn derive_error(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);

    derive::expand(&input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Registers a hand-written `CodedError` implementation so that `?` can find it.
///
/// End the trait path with `CodedError` or `r#CodedError` because the macro cannot resolve a
/// renamed import.
#[proc_macro_attribute]
pub fn register_error(args: TokenStream, input: TokenStream) -> TokenStream {
    let item = parse_macro_input!(input as ItemImpl);

    register_error::expand(args.into(), &item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Derives a notification. Use `#[event(topic = "order.created", version = 1, key = id)]`.
/// `version`, `key`, `durable`, `concurrency`, and `retry(max = 3)` are optional.
/// Omitted options keep their `Message` defaults.
#[proc_macro_derive(Event, attributes(event))]
pub fn derive_event(input: TokenStream) -> TokenStream {
    message::expand(input, message::Kind::Event)
}

/// Derives a job. Use `#[command(topic = "mail.send", key = id, retry(max = 3))]`.
/// Like events, commands accept `version`, `key`, `durable`, `concurrency`, and `retry(max = 3)`.
/// Set `durable = false` to queue the job in memory when the sending handler commits.
#[proc_macro_derive(Command, attributes(command))]
pub fn derive_command(input: TokenStream) -> TokenStream {
    message::expand(input, message::Kind::Command)
}

/// Derives a call. Use `#[request(method = "order.get", response = Order)]`.
/// You can set the stream item type with `stream = Item`, set the schema version with `version`,
/// or serialize calls with `concurrency = 1`. Requests reject `key`, `durable`, and `retry`.
#[proc_macro_derive(Request, attributes(request))]
pub fn derive_request(input: TokenStream) -> TokenStream {
    message::expand(input, message::Kind::Request)
}

// Generates the `Text` enum of `kelson_i18n::texts!`, whose documentation describes it.
#[cfg(feature = "i18n")]
#[doc(hidden)]
#[proc_macro]
pub fn texts(input: TokenStream) -> TokenStream {
    texts::expand(input.into()).into()
}
