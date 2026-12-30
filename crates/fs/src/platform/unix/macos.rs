//! macOS extended ACLs can grant access beyond the Unix permission bits. A new file or directory
//! gets the entries that its parent directory passes on. A private one loses those that allow
//! access, and a replacement gets the entries of its document instead.

mod acl;
mod held;

pub use self::{
    acl::{keep_private, keeps_new_directories_in_place, lift_delete_denials, read_acl, write_acl},
    held::at_held_path,
};
