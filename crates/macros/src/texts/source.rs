//! Reads `<directory>/<language>/*.ftl`. Shown paths use `/` on every system.

mod entry;
mod files;
mod folders;

pub use self::{
    files::{File, errors_file},
    folders::read,
};
