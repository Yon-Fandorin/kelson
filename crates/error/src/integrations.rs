//! Optional integrations with other crates, each behind the feature of the same name.

#[cfg(feature = "axum")]
pub mod axum;
#[cfg(any(feature = "axum", feature = "validator"))]
mod pointer;
#[cfg(feature = "sqlx")]
pub mod sqlx;
#[cfg(feature = "validator")]
pub mod validator;
#[cfg(any(feature = "sqlx", feature = "validator"))]
mod wrapped;
