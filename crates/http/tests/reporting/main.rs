//! Tests of error reports and request spans run in a separate binary because other test threads
//! can register tracing callsites without a subscriber.

#![cfg(test)]

mod errors;
#[path = "../support/headers.rs"]
mod headers;
mod language;
#[path = "../support/reports.rs"]
mod reports;
mod spans;
mod support;
