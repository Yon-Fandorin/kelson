//! Classifies SQLx errors and limits database details in logs.

mod classification;
mod redaction;

pub use self::{classification::classify, redaction::summary};
