//! Operates on files under a pinned parent directory and rejects reparse points.

mod directory;
mod document;
mod entries;
mod file;
mod identity;
mod metadata_change;
mod open_after_rename;
mod path;
mod publish;
mod reparse;
mod security;

pub use self::{
    directory::Directory,
    entries::Entries,
    identity::file_id,
    metadata_change::unchanged,
    path::{reject_device_name, validate_path},
    reparse::reject_reparse,
};
