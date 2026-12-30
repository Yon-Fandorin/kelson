//! Exercises startup, shutdown and global installation in isolated processes.
//!
//! A scenario that needs its own process starts this binary again, and
//! `scenarios::service_process` runs it in that child.
#![cfg(test)]

mod background;
mod background_start;
mod budget;
mod configuration;
mod discard;
#[cfg(feature = "otlp")]
mod export;
mod fixtures;
mod layers;
#[cfg(feature = "http")]
mod listener;
mod outcomes;
mod preparation;
#[cfg(feature = "http")]
mod prepared_listener;
mod probe;
mod requests;
mod rust_log;
mod scenarios;
mod service;
mod telemetry_settings;
#[cfg(unix)]
mod termination;
