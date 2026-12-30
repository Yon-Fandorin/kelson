//! Runs the application from signal registration through the final telemetry flush.

mod budget;
mod discard;
mod flush;
mod outcome;
mod plan;
mod serve;
mod service;
mod startup;
mod supervisor;
mod task;

pub use self::{plan::Service, startup::Inputs, supervisor::start};

#[cfg(test)]
mod fixture;
