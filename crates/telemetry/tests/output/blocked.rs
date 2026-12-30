//! Logging while nothing reads standard error.

use std::{
    env, fs, io,
    io::Write,
    panic,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

use kelson_telemetry::{Config, init};
use tempfile::TempDir;

use super::{probe::PROBE, support};

#[test]
fn a_blocked_standard_error_does_not_stall_logging() {
    if env::var(PROBE).as_deref() == Ok("blocked") && Path::new("telemetry-probe").is_file() {
        let diagnostics = fs::OpenOptions::new().append(true).open("stderr").unwrap();
        let mut progress = diagnostics.try_clone().unwrap();
        panic::set_hook(Box::new(move |info| {
            let _ = writeln!(&diagnostics, "{info}");
        }));

        let handle = init(Config::default()).unwrap();
        // The 4096 events below exceed the combined capacity of the pipe and the queue.
        let line = "x".repeat(1024);
        for _ in 0..4096 {
            tracing::info!(target: "shop", "{line}");
        }

        writeln!(progress, "logging complete, starting flush_stderr").unwrap();
        // The queue is full, so the request is refused without waiting.
        assert!(!handle.flush_stderr(Duration::from_millis(100)));
        fs::File::create_new("complete").unwrap();

        return;
    }

    let dir = TempDir::new().unwrap();
    fs::File::create_new(dir.path().join("telemetry-probe")).unwrap();
    // The parent never reads the pipe, so writing to it blocks once it is full.
    let (unread, stderr) = io::pipe().unwrap();
    fs::File::create_new(dir.path().join("stderr")).unwrap();
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "blocked::a_blocked_standard_error_does_not_stall_logging",
            "--nocapture",
        ])
        .env(PROBE, "blocked")
        .stdout(Stdio::null())
        .stderr(stderr);
    support::run_with_configured_stderr(&mut command, dir.path(), "blocked", || false);
    drop(unread);
}
