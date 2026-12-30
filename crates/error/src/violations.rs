//! Field violations for validation errors.

use serde::Serialize;

use crate::{Args, Error};

/// One invalid field.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "utoipa", schema(as = KelsonErrorViolation))]
#[non_exhaustive]
pub struct Violation {
    /// The field, as a JSON Pointer (RFC 6901) such as `/items/0/qty`.
    pub pointer: String,
    /// The rule that failed, such as `validation.range` or `order.out_of_stock`.
    pub code: String,
    /// The message for this field. In responses, a translation replaces it when one exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub detail: Option<String>,
    /// Public rule parameters, such as `max = 99`.
    #[serde(skip_serializing_if = "Args::is_empty")]
    pub args: Args,
    // An internal error may have a domain code. Only its original kind tells us to skip lookup.
    #[serde(skip)]
    translatable: bool,
}

impl Violation {
    /// Creates a violation of the rule `code` at `pointer`, with no detail or arguments.
    #[must_use]
    pub fn new(pointer: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            pointer: pointer.into(),
            code: code.into(),
            detail: None,
            args: Args::new(),
            translatable: true,
        }
    }

    /// Sets the text used when no translation exists.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());

        self
    }

    /// Sets the arguments. Both default response formats include them.
    #[must_use]
    pub fn with_args(mut self, args: Args) -> Self {
        self.args = args;

        self
    }
}

/// A list of field violations.
///
/// Use it for checks that the validator crate cannot express.
///
/// ```
/// use kelson_error::{Error, Kind, Violations};
///
/// fn check(quantities: &[u32]) -> kelson_error::Result<()> {
///     let mut violations = Violations::new();
///     for (i, qty) in quantities.iter().enumerate() {
///         violations.check(*qty <= 99, format!("/items/{i}/qty"), || {
///             Error::new(Kind::InvalidArgument, "order.qty_too_large").arg("max", 99)
///         });
///     }
///
///     violations.finish()
/// }
///
/// let error = check(&[1, 120]).unwrap_err();
/// assert_eq!(error.code(), "kelson.validation_failed");
/// assert_eq!(error.violations().unwrap().iter().next().unwrap().pointer, "/items/1/qty");
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
    feature = "utoipa",
    schema(as = KelsonErrorViolations, description = "Field violations.")
)]
#[serde(transparent)]
pub struct Violations(Vec<Violation>);

impl Violations {
    /// Creates an empty list.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Calls [`Self::push_error`] if the check fails. Only then does `error` run.
    pub fn check<E: Into<Error>>(
        &mut self,
        ok: bool,
        pointer: impl Into<String>,
        error: impl FnOnce() -> E,
    ) {
        if !ok {
            self.push_error(pointer, error());
        }
    }

    /// Adds the error's code, public message (if set), and arguments at `pointer`.
    /// HTTP and JSON-RPC include these arguments in `errors[].args` even when
    /// [`ResponseField::Args`](crate::ResponseField::Args) is off.
    /// An internal error contributes only its code. The violations that `error` carries itself are
    /// not added, so push each of them with its full pointer.
    pub fn push_error(&mut self, pointer: impl Into<String>, error: impl Into<Error>) {
        let error = error.into();
        let mut violation = Violation::new(pointer, error.code().as_str());
        if error.is_public() {
            violation.detail = error.public_message().map(str::to_owned);
            violation.args = error.args().clone();
        } else {
            violation.translatable = false;
        }

        self.push(violation);
    }

    /// Adds a violation directly.
    pub fn push(&mut self, violation: Violation) {
        self.0.push(violation);
    }

    /// Returns `Ok(())` when there are no violations; otherwise returns a
    /// `kelson.validation_failed` error that carries them.
    ///
    /// # Errors
    ///
    /// Returns the validation error when at least one violation was added.
    pub fn finish(self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::from(self))
        }
    }

    /// Returns the violations in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = &Violation> {
        self.0.iter()
    }

    /// Returns whether the list is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the number of violations.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

// Replaces the detail of each translatable violation with the text `translation` returns for
// it. A violation of an internal error is not passed to `translation`, and `None` keeps the
// detail.
pub fn translate(violations: &mut Violations, translation: impl Fn(&Violation) -> Option<String>) {
    let translatable = violations
        .0
        .iter_mut()
        .filter(|violation| violation.translatable);
    for violation in translatable {
        if let Some(detail) = translation(violation) {
            violation.detail = Some(detail);
        }
    }
}
