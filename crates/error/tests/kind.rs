//! Kind names, gRPC codes, and retry decisions.

use kelson_error::{Kind, Retry};

#[test]
fn default_codes_follow_kind_names() {
    for kind in Kind::ALL.iter().copied() {
        assert_eq!(
            kind.default_code().as_str(),
            format!("kelson.{}", kind.as_str())
        );
    }
}

#[test]
fn only_unavailable_recommends_a_client_retry() {
    let recommended: Vec<_> = Kind::ALL
        .iter()
        .copied()
        .filter(|k| k.client_retry())
        .collect();
    assert_eq!(recommended, [Kind::Unavailable]);
}

#[test]
fn http_and_grpc_codes_match_each_kind() {
    let mappings = [
        (Kind::InvalidArgument, 400, 3),
        (Kind::FailedPrecondition, 400, 9),
        (Kind::Unauthenticated, 401, 16),
        (Kind::PermissionDenied, 403, 7),
        (Kind::NotFound, 404, 5),
        (Kind::AlreadyExists, 409, 6),
        (Kind::Aborted, 409, 10),
        (Kind::ResourceExhausted, 429, 8),
        (Kind::Cancelled, 499, 1),
        (Kind::Unimplemented, 501, 12),
        (Kind::Internal, 500, 13),
        (Kind::Unavailable, 503, 14),
        (Kind::DeadlineExceeded, 504, 4),
    ];
    // The length is not part of the type, so a new kind does not break callers.
    let all: &'static [Kind] = Kind::ALL;
    assert_eq!(mappings.map(|(kind, _, _)| kind), all);
    for (kind, http, grpc) in mappings {
        let code: i32 = kind.grpc_code();
        assert_eq!(kind.http_status(), http, "{kind}");
        assert_eq!(code, grpc, "{kind}");
    }
}

// The wildcard arm compiles without an unreachable pattern only while
// `Retry` is non-exhaustive.
#[test]
fn a_match_on_retry_outside_the_crate_takes_a_wildcard_arm() {
    for retry in [Retry::Backoff, Retry::Never] {
        let name = match retry {
            Retry::Backoff => "backoff",
            Retry::Never => "never",
            _ => "unknown",
        };

        assert_ne!(name, "unknown");
    }
}
