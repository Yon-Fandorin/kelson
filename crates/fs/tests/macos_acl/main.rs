//! What private files, private directories, and replaced documents do with macOS ACLs, and what
//! setting or copying the permissions of an open file does with them.

#![cfg(target_os = "macos")]

mod directories;
mod files;
mod permissions;
mod removal;
mod support;
