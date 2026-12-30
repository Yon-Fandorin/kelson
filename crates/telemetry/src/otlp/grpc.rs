//! Sends OTLP over gRPC. The SDK exports from threads outside Tokio, so the connections run
//! on a runtime of their own.

mod driver;
mod exporters;

pub use self::exporters::exporters;
