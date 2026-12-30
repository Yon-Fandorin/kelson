//! Publication, temporary file cleanup, and errors on either side of the commit.

mod error;
mod staged;
mod write;

pub use self::{
    error::WriteError,
    write::{
        create_at, create_private, rename_new_at, replace_existing, write_at, write_file,
        write_private,
    },
};
