//! Private directories and files, their sidecars, and bounded reads from a single validated handle.

mod directory;
mod open;
mod read;

pub use self::{
    directory::{check_private_dir, create_private_dir, create_private_dir_all},
    open::{open_or_create_at, open_private_append},
    read::{
        private_metadata, private_sidecar_metadata, read_at, read_private, read_private_if_exists,
        read_private_snapshot, read_private_snapshot_if_exists,
    },
};
