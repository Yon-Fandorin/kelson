//! Time limit for OTLP requests and gRPC connections.

use std::time::Duration;

// HTTP limits the entire request. gRPC applies this limit separately to connecting and waiting for
// headers.
pub const EXPORT_TIMEOUT: Duration = Duration::from_secs(3);
