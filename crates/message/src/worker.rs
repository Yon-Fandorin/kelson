//! One scheduler alternates between stores. Only the scheduler assigns handler slots.
//! Each store has its own pending operations, notifications and set of handler tasks.

mod attempt;
mod committed;
mod drive;
mod invoke;
mod lane;
mod lease;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
mod maintenance;
mod results;
mod retry;
mod run;
mod schedule;
mod settings;
#[cfg(feature = "postgres")]
mod shutdown;
mod slots;

#[cfg(test)]
pub use self::drive::drive_with;
pub use self::{drive::drive, lease::Driver, run::Worker, settings::Settings};

#[cfg(test)]
mod tests;
