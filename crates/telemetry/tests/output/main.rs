//! Checks the process-wide subscriber through the bytes a user would see.

#![cfg(test)]

mod blocked;
mod direct;
mod formats;
mod panics;
mod probe;
#[path = "../support/mod.rs"]
mod support;
mod teardown;
