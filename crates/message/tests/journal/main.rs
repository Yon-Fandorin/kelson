//! Exercises the durable API across store closes and restarts.

#![cfg(any(feature = "sqlite", feature = "postgres"))]
#![cfg(test)]

#[cfg(feature = "postgres")]
mod caller;
#[cfg(feature = "postgres")]
mod fixture;
#[cfg(feature = "postgres")]
mod install;
#[cfg(feature = "sqlite")]
mod operators;
#[cfg(feature = "postgres")]
mod postgres;
mod reports;
#[cfg(feature = "postgres")]
mod request;
mod scenarios;
#[cfg(feature = "sqlite")]
mod sqlite;
#[cfg(feature = "postgres")]
mod transaction;
#[cfg(feature = "postgres")]
mod worker;
