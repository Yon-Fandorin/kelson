//! Supervised child processes and their standard streams.

mod handle;
mod pipes;
mod process;
mod spawn;
mod supervise;

pub use self::{
    handle::Child,
    spawn::{SpawnOptions, spawn},
};
