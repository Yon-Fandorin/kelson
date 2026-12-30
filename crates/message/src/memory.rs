//! In-memory delivery state. Each operation changes the queue under one lock.

mod commands;
mod group;
mod line;
mod queue;
mod ready;
mod state;

pub use self::queue::Memory;

#[cfg(test)]
mod tests;
