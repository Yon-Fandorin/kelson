use crate::MessageLimit;

// The number of calls that may wait for a reply.
const MAX_CONCURRENT_REQUESTS: usize = 256;

// Each inbound queue has four times the request limit to make room for requests that the
// peer has cancelled but this side has yet to read.
const RECEIVE_BUFFER_CAPACITY: usize = 1024;

// Room for as many requests as the request limit allows, at 256 KiB of memory each.
const RECEIVE_BUFFER_BYTES: usize = 64 * 1024 * 1024;

// Bounds of one connection.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    // Size of one message in either direction.
    pub message: MessageLimit,

    // Calls that can wait for a reply at once.
    pub max_concurrent_requests: usize,

    // Messages that each inbound queue holds.
    pub receive_buffer_capacity: usize,

    // Estimated bytes of memory that waiting items may take, counted separately for peer messages
    // with subscription events, for call streams, and for refusals with cancellations.
    pub receive_buffer_bytes: usize,

    // Whether an NDJSON reader waits for room in the inbound queues.
    pub wait_when_full: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            message: MessageLimit::default(),
            max_concurrent_requests: MAX_CONCURRENT_REQUESTS,
            receive_buffer_capacity: RECEIVE_BUFFER_CAPACITY,
            receive_buffer_bytes: RECEIVE_BUFFER_BYTES,
            wait_when_full: false,
        }
    }
}
