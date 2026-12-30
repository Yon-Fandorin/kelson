/// An optional member of error responses, turned on with
/// [`Renderer::include`](crate::Renderer::include).
///
/// Without any, the HTTP body (Problem Details) has `code` and `detail`, and the JSON-RPC
/// `data` has `code`. Both add `errors` when the error has field violations, and JSON-RPC adds
/// `retry_after_ms` when it has a retry hint (HTTP sends that as the `Retry-After` header).
/// A member whose value is absent, such as the help of an error without one, is left out even
/// when turned on. A custom body ([`Renderer::with_body`](crate::Renderer::with_body)) ignores
/// these settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ResponseField {
    /// HTTP only: the `status` member, the same value as the response status.
    Status,
    /// HTTP only: the Problem Details `type`, the documentation link or `about:blank`.
    /// Use [`Renderer::include`](crate::Renderer::include) to enable this member or
    /// [`Renderer::with_docs_url`](crate::Renderer::with_docs_url) to enable it and set the link.
    Type,
    /// HTTP only: the Problem Details `title`, the HTTP reason phrase.
    Title,

    /// The kind, such as `not_found`.
    Kind,
    /// How to fix the problem.
    Help,
    /// The error's top-level arguments. Field violations include their own arguments by default.
    Args,
    /// The trace id from the render context.
    TraceId,
}
