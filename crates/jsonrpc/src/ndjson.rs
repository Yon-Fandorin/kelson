//! Exchanges newline-delimited JSON-RPC messages over Tokio byte streams.

mod error;
mod inspect;
mod line;
mod reader;
mod writer;

pub use self::{
    error::FrameError,
    line::Line,
    reader::NdjsonReader,
    writer::{NdjsonWriter, write_encoded},
};
