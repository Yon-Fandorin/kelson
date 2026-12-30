//! Anchors file access, publication, and cleanup to the same open directory.

#[cfg(target_os = "linux")]
mod acl_mode;
mod check_dir;
mod create_dir;
mod deletion;
mod directory;
mod document;
mod entries;
mod file;
mod identity;
#[cfg(target_os = "macos")]
mod macos;
mod metadata_change;
mod nofollow;
mod permissions;
#[cfg(target_os = "linux")]
mod posix_acl;
mod private;
mod publish;

pub use self::{
    directory::Directory,
    entries::Entries,
    identity::file_id,
    metadata_change::{change_time, only_change_time_moved, unchanged},
    nofollow::{open_dir_nofollow, open_dir_nofollow_at},
    permissions::{
        apply_permissions, copy_permissions, copy_permissions_with_mode, set_exact_permissions,
    },
};

#[cfg(all(test, target_os = "macos"))]
mod tests;
