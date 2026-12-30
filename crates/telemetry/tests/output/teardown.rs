//! Logging during thread teardown without an exporter.

use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    thread,
};

use kelson_telemetry::{Config, init};
use tempfile::TempDir;

use super::{
    probe::PROBE,
    support::{self, LIMIT},
};

#[test]
fn a_log_from_a_thread_local_destructor_does_not_abort() {
    if env::var(PROBE).as_deref() == Ok("teardown") && Path::new("telemetry-probe").is_file() {
        struct LastLog;

        impl Drop for LastLog {
            fn drop(&mut self) {
                tracing::info!("thread exit");
            }
        }

        let handle = init(Config::default()).unwrap();
        thread::spawn(|| {
            thread_local! {
                static LAST: LastLog = const { LastLog };
            }

            // This destructor runs after the formatter has lost its buffer.
            LAST.with(|_| ());
            tracing::info!("alive");
        })
        .join()
        .unwrap();
        assert!(handle.flush_stderr(LIMIT));
        fs::File::create_new("complete").unwrap();

        return;
    }

    let dir = TempDir::new().unwrap();
    fs::File::create_new(dir.path().join("telemetry-probe")).unwrap();
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "teardown::a_log_from_a_thread_local_destructor_does_not_abort",
            "--nocapture",
        ])
        .env(PROBE, "teardown")
        .stdout(Stdio::null());

    let text = support::run(&mut command, dir.path(), "teardown", || false);
    assert!(text.contains("alive"), "{text}");
}
