//! Runs a subscriber in its own process, reaps it even if the receiver panics, and finds events in
//! its JSON output.
//!
//! Standard error is written on a separate thread, so Pretty and JSON output
//! probes with no handle left to flush it write `complete`, then wait until
//! the parent has read the last event and writes `release`. The OTLP probe that
//! drops the last handle waits for the collector to write `recorded`.

use std::{
    fs,
    path::Path,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

pub const LIMIT: Duration = Duration::from_secs(20);

struct Probe(Child);

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Services pending requests before checking for exit. Return true from
// `receive` after servicing a request so the next one can run immediately.
pub fn run(
    command: &mut Command,
    directory: &Path,
    case: &str,
    receive: impl FnMut() -> bool,
) -> String {
    command.stderr(fs::File::create(directory.join("stderr")).unwrap());

    run_with_configured_stderr(command, directory, case, receive)
}

// Reads diagnostics from the probe directory even when standard error goes to a pipe.
pub fn run_with_configured_stderr(
    command: &mut Command,
    directory: &Path,
    case: &str,
    mut receive: impl FnMut() -> bool,
) -> String {
    let stderr = directory.join("stderr");
    let mut child = Probe(command.current_dir(directory).spawn().unwrap());

    let start = Instant::now();
    let status = loop {
        if start.elapsed() >= LIMIT {
            let _ = child.0.kill();
            let status = child.0.wait().unwrap();
            let text = fs::read_to_string(stderr).unwrap();
            panic!("timeout in {case} ({status}): {text}");
        }

        if receive() {
            continue;
        }

        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }

        thread::sleep(Duration::from_millis(5));
    };

    let text = fs::read_to_string(stderr).unwrap();
    assert!(status.success(), "{case} ({status}): {text}");
    assert!(
        directory.join("complete").is_file(),
        "missing complete in {case} ({status}): {text}"
    );

    text
}

// Returns the JSON event on standard error that carries `message`.
pub fn json_event(stderr: &str, message: &str) -> Value {
    stderr
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|event| event["fields"]["message"] == message)
        .unwrap_or_else(|| panic!("missing event {message:?} in {stderr}"))
}
