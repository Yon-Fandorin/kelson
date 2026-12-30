//! SQLite persists the input and all of its deliveries in one writer transaction.

mod access;
mod admission;
mod append;
mod command;
mod dead;
mod decode;
mod delivery;
mod error;
mod gate;
mod journal;
mod launch;
mod line;
mod options;
mod outcome;
mod query;
mod receipt;
mod registration;
mod request;
mod retention;
mod space;
mod storage;
mod store;
mod submit;
mod subscription;
mod writer;

#[cfg(test)]
pub use self::store::open_with_clock;
pub use self::{
    access::Access,
    options::SqliteOptions,
    store::{SqliteStore, access, own, prune},
};
