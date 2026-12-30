//! Exercises admission and shutdown through the same handles a service shares.

mod budget;
mod concurrency_limit;
mod faulty_clock;
mod handle;
mod quiesce;
mod shutdown;
#[cfg(all(unix, feature = "signal"))]
// Clippy allows `unwrap` in helper functions only under a plain `cfg(test)`.
#[cfg(test)]
mod signals;
mod spawn;
mod support;
