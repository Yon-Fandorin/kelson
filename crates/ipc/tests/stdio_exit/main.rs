//! Runs the process and pipe scenarios against child modes of this executable.

mod child;
mod exit;
mod group;
#[cfg(target_os = "linux")]
mod linux;
mod pipes;
mod runner;

use self::runner::main;
