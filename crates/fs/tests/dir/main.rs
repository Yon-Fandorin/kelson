//! A held private directory: the names it accepts, and where its files go when the path changes.

mod files;
mod identity;
mod leftovers;
mod lock;
mod names;
mod rename;
mod subdirectories;
mod support;
#[cfg(windows)]
mod windows;
