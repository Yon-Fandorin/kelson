//! Applies gzip to eligible responses that carry no validators.

use axum::{
    Router,
    http::{Extensions, HeaderMap},
};
use tower_http::compression::{
    CompressionLayer,
    predicate::{DefaultPredicate, Predicate},
};

use super::response::VALIDATORS;

pub fn compress(router: Router) -> Router {
    let without_validators = |_, _, headers: &HeaderMap, _: &Extensions| {
        !VALIDATORS.iter().any(|name| headers.contains_key(name))
    };

    let compression = CompressionLayer::new()
        .no_br()
        .no_deflate()
        .no_zstd()
        .compress_when(DefaultPredicate::new().and(without_validators));

    router.layer(compression)
}
