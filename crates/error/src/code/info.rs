use crate::{Kind, status::valid_status};

/// A code an error type can produce, as listed by [`CodedError::codes`](crate::CodedError::codes).
///
/// The code list document and the uniqueness checks are built from these. Message and help
/// templates keep their placeholders as written in the source; `#[derive(Error)]` records an
/// escaped brace (`{{` or `}}`) as a single brace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CodeInfo {
    /// Machine-readable code, such as `order.not_found`.
    pub code: &'static str,
    /// The kind of every error with this code.
    pub kind: Kind,
    /// The HTTP status, which is the kind's status unless the variant overrides it.
    pub status: u16,
    /// Default public message template before arguments are substituted, such as
    /// `order {order_id} not found`. `None` means the kind's common message, as for
    /// [`Kind::Internal`] and most built-in codes.
    pub public_message: Option<&'static str>,
    /// Log message template registered for this code. It can differ from `public_message` when a
    /// variant sets `message = ".."`.
    pub log_message: &'static str,
    /// The help template, if any.
    pub help: Option<&'static str>,
    /// Argument names registered for this code. An individual value can be absent.
    /// Check `kind` to determine whether the arguments are public. [`Kind::Internal`] can have
    /// arguments for logs and records, such as `interruptions` and `limit`. The renderer excludes
    /// internal arguments from translations and responses.
    pub arg_names: &'static [&'static str],
}

impl CodeInfo {
    /// Creates a code with the kind's default status and no help. The log uses `message`.
    /// Clients see the same template except for [`Kind::Internal`], which uses
    /// the kind's common message.
    #[must_use]
    pub const fn new(code: &'static str, kind: Kind, message: &'static str) -> Self {
        let public_message = match kind {
            Kind::Internal => None,
            _ => Some(message),
        };

        Self {
            code,
            kind,
            status: kind.http_status(),
            public_message,
            log_message: message,
            help: None,
            arg_names: &[],
        }
    }

    /// Overrides the HTTP status. Values outside 400 to 599 leave the status unchanged.
    #[must_use]
    pub const fn with_status(mut self, status: u16) -> Self {
        if valid_status(status) {
            self.status = status;
        }

        self
    }

    /// Sets the message clients see, keeping the log message.
    #[must_use]
    pub const fn with_public_message(mut self, message: &'static str) -> Self {
        self.public_message = Some(message);

        self
    }

    /// Sets the help template.
    #[must_use]
    pub const fn with_help(mut self, help: &'static str) -> Self {
        self.help = Some(help);

        self
    }

    /// Declares the names returned by [`CodedError::args`](crate::CodedError::args).
    /// The derive supplies these automatically for public errors.
    #[must_use]
    pub const fn with_arg_names(mut self, names: &'static [&'static str]) -> Self {
        self.arg_names = names;

        self
    }
}
