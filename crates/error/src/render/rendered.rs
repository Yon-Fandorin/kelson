//! Selects the public fields and translations for a rendered error.

use std::time::Duration;

use kelson_i18n::{__private::english, Catalog, Language};
use serde::Serialize;

use super::{
    RenderContext,
    arguments::values,
    context::{catalog_of, language_to_render},
    lookup::Lookup,
};
use crate::{Args, Code, Error, Kind, Violations, status::status_title, violations};

/// An error as users and clients see it. Every output format is built from this.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Rendered {
    /// The HTTP reason phrase of `status`, translated when possible.
    pub title: String,
    /// The message, translated when possible.
    pub detail: String,
    /// Language of the detail, if known. Sent as HTTP metadata only.
    #[serde(skip)]
    pub language: Option<Language>,

    /// Error code, such as `order.not_found`.
    pub code: String,
    /// Error kind. Problem Details bodies and JSON-RPC error data include it only with
    /// [`ResponseField::Kind`](crate::ResponseField::Kind); a custom body receives it regardless.
    pub kind: Kind,
    /// HTTP status from the error or its kind.
    pub status: u16,

    /// How to fix the problem.
    pub help: Option<String>,
    /// Public arguments, empty for internal errors.
    pub args: Args,
    /// Public field violations, translated when possible.
    pub violations: Option<Violations>,

    /// When the client may try again.
    pub retry_after: Option<Duration>,
    /// Trace id from the render context.
    pub trace_id: Option<String>,
    /// The documentation link, if configured.
    pub docs_url: Option<String>,
}

pub fn render_error(
    error: &Error,
    context: &RenderContext,
    catalog: Option<&dyn Catalog>,
    docs_url: Option<&str>,
) -> Rendered {
    let catalogs = [catalog, catalog_of(context)];
    let lookup = language_to_render(context).map(|language| Lookup::new(catalogs, language));
    let lookup = lookup.as_ref();

    let kind = error.kind();
    let public = error.is_public();
    let code = error.code();
    let args = if public {
        error.args().clone()
    } else {
        Args::new()
    };

    let key = code.message_key();
    let filled = values(&args);
    let status = error.status();

    let kind_message = || {
        lookup
            .and_then(|lookup| lookup.message(&format!("kelson-kind-{}", kind.as_str()), &[], None))
            .unwrap_or_else(|| {
                let english = english().default_language();

                (kind.default_message().to_owned(), Some(english))
            })
    };

    let (detail, language) = if public {
        let own = error.public_message();

        lookup
            .and_then(|lookup| lookup.detail(&key, status, &filled, own))
            .or_else(|| own.map(|text| (text.to_owned(), None)))
            .unwrap_or_else(kind_message)
    } else {
        kind_message()
    };

    let help = if public {
        match lookup {
            Some(lookup) => lookup.help(&key, status, &filled, error.help()),
            None => error.help().map(str::to_owned),
        }
    } else {
        None
    };

    let mut translated = if public {
        error.violations().cloned()
    } else {
        None
    };

    if let (Some(lookup), Some(items)) = (lookup, &mut translated) {
        violations::translate(items, |violation| {
            let key = Code::new(&violation.code).message_key();
            let own = violation.detail.as_deref();
            let (text, _) = lookup.message(&key, &values(&violation.args), own)?;

            Some(text)
        });
    }

    let title = lookup
        .and_then(|lookup| lookup.message(&format!("kelson-status-{status}"), &[], None))
        .map_or_else(|| status_title(status).to_owned(), |(title, _)| title);

    let docs_url = docs_url.map(|url| url.replace("{code}", code.as_str()));

    Rendered {
        title,
        detail,
        language,

        code: code.as_str().to_owned(),
        kind,
        status,

        help,
        args,
        violations: translated,

        retry_after: error.retry_after(),
        trace_id: context.trace_id.clone(),
        docs_url,
    }
}

impl Rendered {
    /// Returns the `Retry-After` header value: the retry hint in whole seconds, rounded up.
    #[must_use]
    pub fn retry_after_seconds(&self) -> Option<u64> {
        self.retry_after.map(|after| {
            after
                .as_secs()
                .saturating_add(u64::from(after.subsec_nanos() > 0))
        })
    }
}
