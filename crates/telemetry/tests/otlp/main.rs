//! Exercises the public OTLP path with an isolated subscriber and local receivers.

#![cfg(test)]

mod assertions;
mod collector;
mod command;
mod delivery;
#[path = "../support/field_panic.rs"]
mod field_panic;
mod globals;
#[cfg(feature = "otlp-grpc")]
mod grpc;
mod layers;
mod meters;
mod probe;
mod responses;
mod settings;
mod signals;
mod spans;
#[path = "../support/mod.rs"]
mod support;
mod teardown;
