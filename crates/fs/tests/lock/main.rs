//! File lock contention and guard lifetime.

mod contention;
mod handles;
#[cfg(target_os = "linux")]
mod wait;
