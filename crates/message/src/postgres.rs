//! Stores the durable queue in PostgreSQL.

pub mod access;
mod append;
pub mod attached;
pub mod caller;
mod claim;
mod command;
mod confirmation;
mod dead;
mod decode;
mod destination;
mod error;
mod finish;
mod lease;
mod line;
mod lock;
mod query;
mod receipt;
mod recover;
mod registration;
mod request;
mod retention;
mod returns;
mod schema;
mod store;
mod submit;
mod subscription;
mod transaction;
mod validation;
mod warning;
pub mod work;
mod worker;
mod write;

pub use self::store::PgStore;

#[cfg(test)]
pub mod tests;
