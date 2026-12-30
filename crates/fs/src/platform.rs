//! Directory-relative operations and native permission checks.

mod access;
mod stamp;
mod target;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use self::unix::{
    Directory, Entries, apply_permissions, copy_permissions, copy_permissions_with_mode,
    open_dir_nofollow, open_dir_nofollow_at, set_exact_permissions, unchanged,
};
#[cfg(windows)]
pub use self::windows::{Directory, Entries, unchanged};
pub use self::{
    access::Access,
    stamp::FileStamp,
    target::{
        OpenedFile, Target, directory_itself, is_reserved_name, make_staged, reject_reserved,
    },
};

#[cfg(test)]
mod tests;
