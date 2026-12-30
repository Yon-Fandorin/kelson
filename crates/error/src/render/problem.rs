//! RFC 9457 Problem Details.

use serde::Serialize;

use super::{Rendered, ResponseField};
use crate::{Args, Kind, Violations};

/// RFC 9457 Problem Details, with kelson's extension members. Serialize it with
/// `Content-Type: application/problem+json`, and send the retry hint as the `Retry-After` header
/// ([`Rendered::retry_after_seconds`]). Members the renderer leaves out are `None` or empty and
/// are not serialized.
///
/// By default, the renderer includes `detail` and `code`. It adds `errors` for field violations.
/// Use [`Renderer::include`](crate::Renderer::include) to add other members (see
/// [`ResponseField`]).
/// The RFC defines `type`, `title`, `status`, and `detail`. The rest are extensions.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
    feature = "utoipa",
    schema(as = KelsonErrorProblem, description = "RFC 9457 Problem Details.")
)]
#[non_exhaustive]
pub struct Problem {
    /// The documentation link or `about:blank`.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub r#type: Option<String>,
    /// The HTTP reason phrase.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub title: Option<String>,
    /// The HTTP status code.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub status: Option<u16>,
    /// The message.
    pub detail: String,

    /// The machine-readable error code.
    pub code: String,
    /// The kind of failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub kind: Option<Kind>,
    /// How to fix the problem.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub help: Option<String>,
    /// The error's public arguments.
    #[serde(skip_serializing_if = "Args::is_empty")]
    pub args: Args,
    /// The fields that failed validation.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "errors")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub violations: Option<Violations>,
    /// The trace ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(nullable = false))]
    pub trace_id: Option<String>,
}

// Builds Problem Details with the optional members in `fields`.
pub fn problem_details(rendered: &Rendered, fields: &[ResponseField]) -> Problem {
    let has = |field| fields.contains(&field);

    Problem {
        r#type: has(ResponseField::Type).then(|| {
            rendered
                .docs_url
                .clone()
                .unwrap_or_else(|| "about:blank".to_owned())
        }),
        title: has(ResponseField::Title).then(|| rendered.title.clone()),
        status: has(ResponseField::Status).then_some(rendered.status),
        detail: rendered.detail.clone(),

        code: rendered.code.clone(),
        kind: has(ResponseField::Kind).then_some(rendered.kind),
        help: rendered.help.clone().filter(|_| has(ResponseField::Help)),
        args: if has(ResponseField::Args) {
            rendered.args.clone()
        } else {
            Args::new()
        },
        violations: rendered.violations.clone(),
        trace_id: rendered
            .trace_id
            .clone()
            .filter(|_| has(ResponseField::TraceId)),
    }
}
