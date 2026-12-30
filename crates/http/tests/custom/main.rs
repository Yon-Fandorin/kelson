//! Custom rendering uses a separate process because the renderer is global.

#![cfg(test)]

#[path = "../support/chain.rs"]
mod chain;
mod renderer;
#[path = "../support/reports.rs"]
mod reports;
