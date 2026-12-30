#![cfg_attr(docsrs, feature(doc_cfg))]

//! Errors with stable codes, translated messages and HTTP Problem Details.
//!
//! One error definition produces a machine-readable code (`order.not_found`), a message for
//! people, RFC 9457 Problem Details for HTTP, terminal text, retry decisions, and log fields.
//!
//! ```
//! # #[cfg(feature = "derive")] fn main() {
//! use kelson_error::{Error, Kind, Result};
//!
//! #[derive(Debug, Error)]
//! pub enum OrderError {
//!     #[error(NotFound, "order {order_id} not found")]
//!     NotFound { order_id: String },
//!
//!     #[error(FailedPrecondition, "order {order_id} is already shipped",
//!             help = "cancel the shipment first")]
//!     AlreadyShipped { order_id: String },
//! }
//!
//! fn cancel(order_id: &str, shipped: bool) -> Result<()> {
//!     kelson_error::ensure!(!shipped, OrderError::AlreadyShipped { order_id: order_id.into() });
//!     Ok(())
//! }
//!
//! let error = cancel("o-1", true).unwrap_err();
//! assert_eq!(error.code(), OrderError::ALREADY_SHIPPED);
//! assert_eq!(error.kind(), Kind::FailedPrecondition);
//! assert_eq!(error.help(), Some("cancel the shipment first"));
//! # }
//! # #[cfg(not(feature = "derive"))] fn main() {}
//! ```
//!
//! ## Choose a feature
//!
//! Depend on `kelson-error` under that name so generated code can find `::kelson_error`.
//! Only `derive` is on by default.
//!
//! | Feature | What it adds |
//! | --- | --- |
//! | `derive` | `#[derive(Error)]` and `#[register_error]` |
//! | `axum` | HTTP error responses, `Path`, `Query`, `Json`, and `init_http_renderer` |
//! | `utoipa` | `ToSchema` for [`Problem`] and its fields with utoipa 6 |
//! | `sqlx` | Maps sqlx 0.9 errors to kinds, including missing rows to [`Kind::NotFound`] |
//! | `validator` | Field violations from validator 0.21 |
//! | `testkit` | `assert_catalog!`, `assert_code!`, `assert_unique_codes!` and, with `axum`, `assert_problem` |
//!
//! Use the listed sqlx and validator versions. Errors from a different version
//! of the crate can have a different Rust type and fall back to [`Kind::Internal`].
//!
//! ## Define a domain error
//!
//! `use kelson_error::Error` imports both the common error type and the derive. Derive it on a
//! concrete enum or struct. Use `?` to convert it to [`Error`](struct@Error) at the handler
//! boundary. Unrecognized errors become [`Kind::Internal`]. To preserve an unregistered
//! [`CodedError`], use [`Error::from_coded`].
//!
//! The first word in `#[error(NotFound, "order {id} not found")]` selects a [`Kind`].
//! An enum can set a default with `#[error(Internal)]` so its variants can omit the kind.
//! The string supplies `Display` for logs and the fallback public message.
//!
//! | Option | Effect |
//! | --- | --- |
//! | `code = "order.not_found"` | Overrides the generated code. Required on a struct. |
//! | `message = ".."` | Replaces the public message while keeping the log text. |
//! | `help = ".."` | Suggests a fix. Include [`ResponseField::Help`] to send it. |
//! | `retry = never` or `retry = backoff` | Overrides the kind's handler retry policy. |
//! | `status = 422` | Overrides the HTTP status with a value from 400 to 599. |
//!
//! By default `OrderError::NotFound` gets the code `order.not_found` and the constant
//! `OrderError::NOT_FOUND`. When a variant already has the constant's name, the derive
//! appends `_CODE` to the constant (`DB` becomes `DB_CODE`).
//! Set `#[error(prefix = "orders")]` on the enum to change the prefix.
//! Set `package.metadata.kelson.errors.code-style` in the defining package's `Cargo.toml` to
//! change generated codes, for example `"SCREAMING_SNAKE_CASE"`. Supported styles are
//! `lowercase`, `UPPERCASE`, `PascalCase`, `camelCase`, `snake_case`, `SCREAMING_SNAKE_CASE`,
//! `kebab-case`, and `SCREAMING-KEBAB-CASE`. Add `dot.` to retain the type/variant separator.
//! An explicit `prefix` retains its value and uses a dot before the styled variant. An explicit
//! `code` overrides generation. The derive reserves `kelson.` for built-ins. See
//! [`is_valid_code`] for accepted explicit codes. Keep published codes stable across renames
//! and style changes with `code = ".."`.
//!
//! ## Keep private fields out of responses
//!
//! On public errors, named fields become [`Args`] even when the public message omits them.
//! The derive excludes sources, backtraces and fields marked with `skip`, `retry_after` or
//! `violations`.
//! Translations and custom bodies can read these arguments. [`ResponseField::Args`] controls
//! the top-level `args` field. Field violations include their own arguments by default.
//! Use `#[error(skip)]` on log-only fields. Keep secrets out of logs too.
//!
//! ```
//! # #[cfg(feature = "derive")] fn main() {
//! use kelson_error::{Error, RenderContext, Renderer, ResponseField};
//!
//! #[derive(Debug, Error)]
//! enum OrderError {
//!     #[error(PermissionDenied, "policy {policy} denied order {id}",
//!             message = "cannot cancel order {id}")]
//!     Denied { id: u64, #[error(skip)] policy: String },
//! }
//!
//! let error = Error::from(OrderError::Denied { id: 42, policy: "staff_only".into() });
//! let renderer = Renderer::new().include([ResponseField::Args]);
//! let problem = renderer.problem(&error, &RenderContext::new());
//! assert_eq!(problem.detail, "cannot cancel order 42");
//! assert!(problem.args.get("id").is_some());
//! assert!(problem.args.get("policy").is_none());
//! # }
//! # #[cfg(not(feature = "derive"))] fn main() {}
//! ```
//!
//! Public messages and help reject skipped fields, sources, backtraces, tuple fields, debug
//! (`:?`) and pointer (`:p`) formatting. [`Kind::Internal`] always uses a generic message and
//! hides arguments, help, and violations.
//! In all templates, use numeric literals for width and precision, as in `{price:>8.2}`.
//!
//! ## Wrap a cause
//!
//! - `#[source]` or a field named `source` links the underlying error for logs.
//! - `#[from]` also generates a `From` conversion for `?`. It requires a single field.
//! - `#[error(transparent)]` on a single-field variant forwards the inner [`CodedError`]'s code,
//!   kind, and other metadata. Add `#[from]` on the field for automatic conversion. The registry
//!   and duplicate checks only see the inner type's codes if it is registered.
//! - A source can be an `Option<T>`, for a failure that does not always have a cause. When it is
//!   `None`, the error has no source. `#[from]` on it generates `From<T>`, and the wrapping helper
//!   described below takes `T`. A log message shows such a field with `{source:?}`, not `{source}`,
//!   and `transparent` does not accept one. The derive recognizes `Option<T>`,
//!   `std::option::Option<T>`, and `core::option::Option<T>` as written, so an alias of them does
//!   not compile.
//!
//! Avoid an inherent `__kelson_as_dyn_error` method on a source or transparent inner type because
//! the derive can call it and report the wrong cause.
//!
//! Use [`Context`] to add a log message without changing what clients see. A
//! `#[error(retry_after)]` field of type `Duration` supplies a retry hint. A
//! `#[error(violations)]` field of type [`Violations`] supplies field errors. Each field can
//! carry at most one of `skip`, `retry_after`, or `violations`.
//!
//! ## Send a response
//!
//! [`Renderer`] sends `code` and `detail` in an HTTP [`Problem`] and adds `errors` for field
//! violations. Use [`Renderer::include`] to add fields or [`Renderer::with_body`] to replace
//! the body. For JSON-RPC responses, pass the renderer to `kelson_jsonrpc::JsonRpcError::render`.
//!
//! ```
//! use kelson_error::{Error, Kind, RenderContext, Renderer};
//!
//! let error = Error::new(Kind::NotFound, "order.not_found")
//!     .with_public_message("order 99 not found");
//! let renderer = Renderer::new();
//! let rendered = renderer.render(&error, &RenderContext::new());
//! assert_eq!(rendered.status, 404);
//! assert_eq!(renderer.http_body(&rendered)["code"], "order.not_found");
//! ```
//!
//! ## Translate a response
//!
//! Set the request's language with [`RenderContext::with_language`], one of the application's
//! [`Languages`](kelson_i18n::Languages). kelson's own errors have English and Korean messages
//! without further setup.
//!
//! ```
//! use kelson_error::{Error, Kind, RenderContext, Renderer};
//! use kelson_i18n::Languages;
//!
//! let languages = Languages::new(["en", "ko"])?;
//! let context = RenderContext::new().with_language(languages.for_header("ko-KR"));
//! let error = Error::new(Kind::NotFound, "order.not_found");
//! let rendered = Renderer::new().render(&error, &context);
//! assert_eq!(rendered.detail, "요청한 리소스를 찾을 수 없습니다.");
//! # Ok::<(), kelson_i18n::InvalidLanguage>(())
//! ```
//!
//! The application's translations are the messages of `errors.ftl` in a
//! [`texts!`](kelson_i18n) module: pass its `all()` to [`Renderer::with_catalog`], or to
//! `Http::texts` of `kelson-http`, and check
//! it with `assert_catalog!` in a test, which can require a message for every public code.
//! Translation keys replace dots with `-` and literal hyphens with `--`; codes starting with a
//! digit gain a `code---` prefix.
//! `.help` is the help of an error. Translations from elsewhere, such as a database, implement
//! [`kelson_i18n::Catalog`].
//!
//! ## Handle axum requests
//!
//! With the `axum` feature, import `Path`, `Query`, and `Json` from `kelson_error` to use
//! the same renderer for extraction failures and handler errors. The original axum extractors
//! keep their own rejection responses. Put `Json` last because it consumes the body.
//!
//! Bad parameters and malformed JSON return 400. A required JSON body with a missing or
//! unsupported content type returns 415. A JSON type mismatch returns 422.
//! All three use `kelson.invalid_request`.
//! A body over axum's extraction limit returns 413 with `kelson.payload_too_large`.
//! Server errors reported by an extractor and failures to serialize a `Json` response
//! use `kelson.internal`.
//!
//! Wrap the router with `kelson_http::Http` to give each request a context with its language,
//! and pass a custom renderer to `Http::renderer`. Without `kelson-http`, initialize the
//! renderer once at startup, before any error response. Otherwise the first response installs
//! the default. The adapter uses an empty [`RenderContext`] outside
//! `RenderContext::scope_http`; `Error::into_http_response` takes an explicit one.
//!
//! ```
//! # #[cfg(feature = "axum")] fn main() -> kelson_error::Result<()> {
//! use kelson_error::{Json, Path, Query, Renderer, ResponseField, Result, init_http_renderer};
//! use kelson_error::axum::{Router, routing::get};
//! use kelson_error::serde::Deserialize;
//!
//! #[derive(Deserialize)]
//! #[serde(crate = "kelson_error::serde")]
//! struct Filter { page: u32 }
//!
//! async fn orders(Path(user): Path<u64>, Query(filter): Query<Filter>) -> Result<Json<(u64, u32)>> {
//!     Ok(Json((user, filter.page)))
//! }
//!
//! fn routes() -> Result<Router> {
//!     init_http_renderer(Renderer::new().include([ResponseField::Help]))?;
//!     Ok(Router::new().route("/users/{user}/orders", get(orders)))
//! }
//! # let _app = routes()?;
//! # Ok(()) }
//! # #[cfg(not(feature = "axum"))] fn main() {}
//! ```
//!
//! ## Report field violations
//!
//! With `validator`, responses omit the input parameters `value` and `other`. Keep custom
//! messages and other parameters safe to publish. Use `input.validate()?` to get field
//! violations. Kelson also recognizes `Box<ValidationErrors>` and `Arc<ValidationErrors>`.
//! A single `ValidationError` has no field path and converts to `Internal`. [`Error::report`]
//! and [`Error::to_record`] show only the rule name for a direct conversion or one layer of
//! `Box` or `Arc`.
//! Nested wrappers can expose rejected values. A domain error keeps its own code and
//! message, including any values the caller formatted into it. The original sources can
//! still contain input values.
//! Pointers use Rust field names without the `r#` of raw identifiers. The reserved key
//! `__all__` points at the struct. A list under `_tmp_validator` contributes only
//! its indices, so a top-level array can produce `/0/qty`. Validator reports
//! iteration positions for maps and sets, losing the original keys or order.
//! Use [`Violations`] for map keys, stable set positions or fields that conflict
//! with these reserved names.
//!
//! Validator 0.21 can panic while recording rejected integers or range bounds
//! below `i64::MIN` or above `u64::MAX`. If you validate such values, enable
//! `serde_json/arbitrary_precision` in your app. This also affects other users
//! of the same `serde_json` version. Decimal inputs can then fail to deserialize
//! through `flatten`, untagged enums and internally tagged enums.
//!
//! ## Test your codes
//!
//! The derive rejects duplicates within an enum. Enable the `testkit` feature on the
//! `kelson-error` dev-dependency and put `#[cfg(test)] kelson_error::assert_unique_codes!();`
//! in the crate defining the errors.
//! A separate integration test must link every library it checks with `use my_app as _;`.
//! Use `kelson_error::assert_code!(result, OrderError::NOT_FOUND)` to test a single result.
//! To share a list of codes and example responses, call [`docs::error_codes_markdown`].
//!
//! ## Generated names
//!
//! Generated code uses local names that start with `__kelson_`; do not define constants with that
//! prefix.
//!
//! A variant with a source and other fields also gets a wrapping helper, such as
//! `OrderError::read(path)` for a variant with a source and a `path` field. Helpers do not leave
//! your crate: those of a `pub` enum are `pub(crate)`, and those of a narrower enum have its
//! visibility. A package's `src/main.rs`, `tests/` and `examples/` are separate crates from its
//! library. There, build the variant yourself:
//! `.map_err(|source| OrderError::Read { path, source })`. Helpers take parameters named after
//! the fields, so a constant with the same name as such a field, in the same scope, does not
//! compile with them. Turn them off with `#[error(helpers = false)]` on the enum.

// Run the package README examples with the integrations they use.
#![cfg_attr(
    all(
        doctest,
        feature = "derive",
        feature = "axum",
        feature = "sqlx",
        feature = "validator",
        feature = "testkit"
    ),
    doc = include_str!("../README.md")
)]

#[doc(hidden)]
pub mod __private;
mod args;
pub mod builtin;
mod code;
mod coded_error;
mod context;
pub mod docs;
mod ensure;
mod error;
mod integrations;
mod kind;
mod registry;
mod render;
mod retry;
mod status;
#[cfg(feature = "testkit")]
pub mod testkit;
mod violations;

#[cfg(feature = "axum")]
pub use axum;
#[cfg(feature = "derive")]
pub use kelson_macros::{Error, register_error};
pub use serde;
pub use serde_json;

#[cfg(feature = "axum")]
pub use self::integrations::axum::{
    ErrorExtension, HttpRendererAlreadySet, Json, Path, Query, init_http_renderer,
};
pub use self::{
    args::Args,
    code::{Code, CodeInfo, is_valid_code},
    coded_error::CodedError,
    context::Context,
    error::{Error, ErrorRecord, Result},
    kind::Kind,
    registry::registered_codes,
    render::{Problem, RenderContext, Rendered, Renderer, ResponseField},
    retry::Retry,
    violations::{Violation, Violations},
};
