use tokio::io::{Stdin, Stdout, stdin, stdout};

/// Returns this process's standard input and output as Tokio byte streams.
///
/// Call this once and keep the same reader for the entire exchange. A cancelled
/// read can still consume bytes that a new reader would miss. Reserve stdout
/// for messages and send logs to stderr.
///
/// The parent should close the stdin pipe to signal EOF and keep reading
/// stdout until the child exits. Cancelling an operation does not stop a
/// blocking read or write that Tokio has started. Such an operation can
/// delay runtime shutdown until the parent closes or services the pipe.
pub fn stdio() -> (Stdin, Stdout) {
    (stdin(), stdout())
}
