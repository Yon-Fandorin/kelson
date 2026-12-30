//! The common error type, its constructors and conversions.

use std::{
    any::TypeId, borrow::Cow, collections::HashSet, error::Error as StdError, fmt, iter,
    ops::Deref, ptr, result, time::Duration,
};

use serde::{Serialize, de::DeserializeOwned};

use super::{classification::classify, inner::Inner, message::Message};
use crate::{
    __private::AsDynError, Args, Code, CodedError, Kind, Retry, Violations, builtin,
    status::valid_status,
};

/// `Result` with [`Error`] as the default error type.
pub type Result<T, E = Error> = result::Result<T, E>;

/// The error type shared by message handlers, HTTP handlers, and clients.
///
/// Use `?` with any error that implements `std::error::Error + Send + Sync + 'static`.
/// For a boxed trait object, use [`Error::from_boxed`].
///
/// - An error whose type is registered with a [`CodedError`](crate::CodedError) implementation (the
///   derive, or `#[register_error]`) keeps its kind, code, and public arguments. Convert an
///   unregistered implementation, such as a generic one, with [`Error::from_coded`].
/// - With the `sqlx` feature, `sqlx::Error::RowNotFound` becomes [`Kind::NotFound`] and a unique
///   violation becomes [`Kind::AlreadyExists`]. After checking constraints, Kelson uses SQLSTATE to
///   recognize outages ([`Kind::Unavailable`]) and transaction conflicts ([`Kind::Aborted`]).
/// - With the `validator` feature, `validator::ValidationErrors` becomes `kelson.validation_failed`
///   with field violations.
/// - Other standard errors become [`Kind::Internal`]. Clients see a generic message.
///
/// The value is a single pointer, so `Result<T, Error>` stays small.
///
/// For the same reason as `anyhow::Error`, this type does not implement `std::error::Error`:
/// doing so would make the blanket `From` conflict with `From<T> for T`. It dereferences to the
/// underlying `std::error::Error`. The kelson derive accepts `#[source] Error` directly and keeps
/// its context. In a function returning `Result<_, Box<dyn std::error::Error>>`, with or without
/// `Send + Sync`, `?` converts this error just like [`Error::into_boxed_dyn_error`].
pub struct Error(Box<Inner>);

impl Error {
    /// Creates a one-off error from a static string or a [`Code`] constant.
    ///
    /// A built-in code used with its own kind supplies its HTTP status and any public message it
    /// defines. Domain codes use the kind's status. Supply [`Self::with_public_message`] for custom
    /// text or convert a domain error with `?` to keep its message, status, and other metadata.
    ///
    /// ```
    /// use kelson_error::{Error, Kind};
    ///
    /// let error = Error::new(Kind::NotFound, "order.not_found").arg("order_id", "o-1");
    /// assert_eq!(error.code(), "order.not_found");
    /// assert_eq!(error.status(), 404);
    /// ```
    #[must_use]
    pub fn new(kind: Kind, code: impl Into<Code<'static>>) -> Self {
        Self(Box::new(Inner::from_code(kind, code.into().as_str())))
    }

    /// Creates an error with only a kind. Its code is the kind's fallback code, such as
    /// `kelson.unavailable`.
    #[must_use]
    pub fn from_kind(kind: Kind) -> Self {
        Self::new(kind, kind.default_code())
    }

    /// Creates an internal error with a message for logs, like `anyhow!`. The message never
    /// reaches clients.
    #[must_use]
    pub fn msg(message: impl fmt::Display) -> Self {
        Self(Box::new(Inner::new(
            Kind::Internal,
            builtin::INTERNAL.as_str(),
            Box::new(Message::Diagnostic(message.to_string())),
        )))
    }

    /// Converts an error using its [`CodedError`] implementation directly, without the registry.
    #[must_use]
    pub fn from_coded<E: CodedError>(error: E) -> Self {
        Self(Box::new(Inner::from_coded(Box::new(error))))
    }

    /// Classifies the error inside the box. For a result with error type
    /// `Box<dyn std::error::Error + Send + Sync>`, use `.map_err(Error::from_boxed)?`.
    /// The boxed trait object does not implement `std::error::Error`.
    ///
    /// For a registered error type `E`, use `.map_err(|err: Box<E>| Error::from_boxed(err))?`
    /// to keep the code and retry policy of `E`. Applying `?` directly classifies `Box<E>`
    /// itself, which defaults to [`Kind::Internal`] unless separately registered.
    #[must_use]
    pub fn from_boxed(error: Box<dyn StdError + Send + Sync + 'static>) -> Self {
        Self(Box::new(classify(None, error)))
    }

    /// Adds a value or reference for translations and clients. A later argument with the same
    /// name replaces the earlier one. [`Args`] describes how values are stored.
    #[must_use]
    pub fn arg(mut self, name: impl Into<Cow<'static, str>>, value: impl Serialize) -> Self {
        self.0.args.insert(name, &value);

        self
    }

    /// Sets the fallback text for public errors. This also updates the default
    /// display text from [`Self::new`] or [`Self::from_kind`]. Explicit diagnostics
    /// from [`Self::msg`] and context on a missing option stay in the log.
    #[must_use]
    pub fn with_public_message(mut self, message: impl Into<String>) -> Self {
        self.0.set_public_message(message.into());

        self
    }

    /// Sets how to fix the problem.
    #[must_use]
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.0.help = Some(help.into());

        self
    }

    /// Attaches field violations.
    #[must_use]
    pub fn with_violations(mut self, violations: Violations) -> Self {
        self.0.set_violations(violations);

        self
    }

    /// Sets when the client may try again. HTTP sends it as `Retry-After`.
    #[must_use]
    pub fn with_retry_after(mut self, after: Duration) -> Self {
        self.0.retry_after = Some(after);

        self
    }

    /// Overrides whether a message handler retries this error.
    #[must_use]
    pub fn with_handler_retry(mut self, retry: Retry) -> Self {
        self.0.retry = Some(retry);

        self
    }

    /// Overrides the HTTP status. Only error statuses (400 to 599) are accepted; other values
    /// are ignored.
    #[must_use]
    pub fn with_status(mut self, status: u16) -> Self {
        if valid_status(status) {
            self.0.status = Some(status);
        } else {
            tracing::debug!(target: "kelson::error", status, "ignoring a status outside 400-599");
        }

        self
    }

    /// Adds context for logs and terminal output. Context never reaches HTTP or JSON-RPC
    /// responses, and it does not change the kind, code, or public message.
    #[must_use]
    pub fn context(mut self, context: impl fmt::Display) -> Self {
        self.0.cause.contexts.push(context.to_string());

        self
    }

    /// Returns the kind.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.0.kind
    }

    /// Returns the code.
    #[must_use]
    pub fn code(&self) -> Code<'static> {
        Code::new(self.0.code)
    }

    /// Returns the arguments. Clients see them only for public errors (see
    /// [`Error::is_public`]); an internal error keeps arguments set with [`Error::arg`] for logs
    /// and records.
    #[must_use]
    pub fn args(&self) -> &Args {
        &self.0.args
    }

    /// Deserializes an argument from the JSON that [`Args`] stores. Returns `None` if the key is
    /// missing or deserialization fails. Read an argument that was `None` as an `Option`.
    /// When narrowing a float, check the result if you need a finite value.
    /// For example, reading `f64::MAX` as `f32` can produce infinity.
    #[must_use]
    pub fn arg_value<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        self.0
            .args
            .get(name)
            .and_then(|value| serde_json::from_value(value.clone()).ok())
    }

    /// Returns the stored public message, if any.
    ///
    /// For public errors, [`Renderer`](crate::Renderer) uses this message when no translation
    /// for the code is available. For [`Kind::Internal`], it always uses the kind's common message.
    #[must_use]
    pub fn public_message(&self) -> Option<&str> {
        self.0.public_message.as_deref()
    }

    /// Returns how to fix the problem, if known.
    #[must_use]
    pub fn help(&self) -> Option<&str> {
        self.0.help.as_deref()
    }

    /// Returns field violations, for validation errors.
    #[must_use]
    pub fn violations(&self) -> Option<&Violations> {
        self.0.violations.as_ref()
    }

    /// Returns when the client may try again, as set on the error.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        self.0.retry_after
    }

    /// Returns whether a message handler retries this error: the error's own setting, or else
    /// the default for its kind.
    #[must_use]
    pub fn handler_retry(&self) -> Retry {
        self.0.retry.unwrap_or_else(|| self.0.kind.handler_retry())
    }

    /// Returns the HTTP status.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.0.status.unwrap_or_else(|| self.0.kind.http_status())
    }

    /// Returns the context added with [`Error::context`], innermost first.
    #[must_use]
    pub fn contexts(&self) -> &[String] {
        &self.0.cause.contexts
    }

    /// Returns whether the kind allows clients to see the error's arguments, message, help, and
    /// violations. Returns false for [`Kind::Internal`].
    ///
    /// Standard Problem Details and default JSON-RPC `data` include top-level arguments and help
    /// only when the corresponding values are present in the rendered error and
    /// [`Renderer::include`](crate::Renderer::include) enables
    /// [`ResponseField::Args`](crate::ResponseField::Args) and
    /// [`ResponseField::Help`](crate::ResponseField::Help), respectively.
    #[must_use]
    pub fn is_public(&self) -> bool {
        self.0.kind != Kind::Internal
    }

    /// Returns the underlying error, if it is a `T`.
    #[must_use]
    pub fn downcast_ref<T: StdError + 'static>(&self) -> Option<&T> {
        self.0.cause.source.downcast_ref::<T>()
    }

    /// Returns whether the underlying error is a `T`.
    #[must_use]
    pub fn is<T: StdError + 'static>(&self) -> bool {
        self.0.cause.source.is::<T>()
    }

    /// Returns the underlying error followed by its sources. Traversal stops on a repeated
    /// trait object if an error returns a cycle.
    ///
    /// These are the original errors. A wrapped validation error may display rejected values.
    /// With the `validator` feature, `{error:#}` and [`Self::to_record`] summarize validation
    /// errors they recognize, including those inside a single `Box` or `Arc`. Nested wrappers
    /// can hide the error type and expose rejected values in their own messages.
    pub fn source_chain(&self) -> impl Iterator<Item = &(dyn StdError + 'static)> {
        let first: &(dyn StdError + 'static) = self.as_ref();
        let mut seen = HashSet::new();

        iter::successors(Some(first), move |&error| {
            let next = error.source()?;

            // A wrapper and its first field can share an address. Compare the full trait objects.
            seen.insert(ptr::from_ref(error));

            (!seen.contains(&ptr::from_ref(next))).then_some(next)
        })
    }

    /// Converts into a `std::error::Error`, for use as the source of another error.
    ///
    /// Without context, this is the underlying error itself, so it can be downcast. With context,
    /// the result displays the context and has the underlying error as its source.
    /// The box does not retain this wrapper's metadata. [`Self::from_boxed`] classifies the
    /// boxed error again and may return a different code or kind.
    #[must_use]
    pub fn into_boxed_dyn_error(self) -> Box<dyn StdError + Send + Sync + 'static> {
        let cause = self.0.cause;
        if cause.contexts.is_empty() {
            return cause.source;
        }

        Box::new(cause)
    }
}

impl<E: StdError + Send + Sync + 'static> From<E> for Error {
    fn from(error: E) -> Self {
        Self(Box::new(classify(Some(TypeId::of::<E>()), Box::new(error))))
    }
}

impl From<Error> for Box<dyn StdError + Send + Sync + 'static> {
    fn from(error: Error) -> Self {
        error.into_boxed_dyn_error()
    }
}

impl From<Error> for Box<dyn StdError + 'static> {
    fn from(error: Error) -> Self {
        error.into_boxed_dyn_error()
    }
}

impl From<Violations> for Error {
    fn from(violations: Violations) -> Self {
        Self(Box::new(Inner::from_violations(violations)))
    }
}

impl AsDynError<'static> for Error {
    fn __kelson_as_dyn_error(&self) -> &(dyn StdError + 'static) {
        if self.contexts().is_empty() {
            return self.as_ref();
        }

        &self.0.cause
    }
}

impl Deref for Error {
    type Target = dyn StdError + Send + Sync + 'static;

    fn deref(&self) -> &Self::Target {
        &*self.0.cause.source
    }
}

impl AsRef<dyn StdError + Send + Sync + 'static> for Error {
    fn as_ref(&self) -> &(dyn StdError + Send + Sync + 'static) {
        &*self.0.cause.source
    }
}
