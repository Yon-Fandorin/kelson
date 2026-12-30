//! Checks of private files and directories across creation, reads, writes, and appends.

mod append;
mod directory;
mod metadata;
mod paths;
mod permissions;
mod read;
mod support;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_repair;
