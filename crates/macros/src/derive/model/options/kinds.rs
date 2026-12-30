//! Recognizes error kinds in enum, variant and struct attributes.

use syn::Ident;

// Mirrors the variants of `kelson_error::Kind`.
const KINDS: &[&str] = &[
    "InvalidArgument",
    "FailedPrecondition",
    "Unauthenticated",
    "PermissionDenied",
    "NotFound",
    "AlreadyExists",
    "Aborted",
    "ResourceExhausted",
    "Cancelled",
    "Unimplemented",
    "Internal",
    "Unavailable",
    "DeadlineExceeded",
];

pub fn kind_of(word: &Ident) -> Option<Ident> {
    KINDS
        .contains(&word.to_string().as_str())
        .then(|| word.clone())
}

pub fn unknown_kind(word: &Ident) -> syn::Error {
    syn::Error::new(
        word.span(),
        format!(
            "unknown kind `{word}`; expected one of: {}",
            KINDS.join(", ")
        ),
    )
}
