//! Runs scenarios in child processes and captures their output.

#[cfg(unix)]
use std::io;
use std::{
    env, fs,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use tempfile::TempDir;

pub const PROBE: &str = "KELSON_TEST_SCENARIO";

#[cfg(unix)]
pub const BLOCKED_STDERR: &str = "KELSON_TEST_BLOCKED_STDERR";

pub const LIMIT: Duration = Duration::from_secs(20);

pub struct Probe {
    case: &'static str,
    pub directory: TempDir,
    child: Child,
    start: Instant,
    // Keep the blocked stderr pipe open while the child runs.
    #[cfg(unix)]
    _unread: Option<io::PipeReader>,
}

impl Probe {
    pub fn start(case: &'static str) -> Self {
        Self::start_with(case, |_| {})
    }

    #[cfg(unix)]
    pub fn start_blocked(case: &'static str) -> Self {
        let (unread, stderr) = full_pipe();
        let mut probe = Self::start_with(case, |command| {
            command.stderr(stderr).env(BLOCKED_STDERR, "1");
        });
        probe._unread = Some(unread);

        probe
    }

    pub fn start_with(case: &'static str, configure: impl FnOnce(&mut Command)) -> Self {
        let directory = TempDir::new().unwrap();
        let path = directory.path();
        fs::write(path.join("probe"), []).unwrap();
        let mut command = Command::new(env::current_exe().unwrap());
        for (key, _) in env::vars_os() {
            let name = key.to_string_lossy().to_ascii_uppercase();
            if name.starts_with("KELSON_")
                || name.starts_with("ORDERS__")
                || name == "ORDERS_PROFILE"
                || name.starts_with("OTEL_")
                || name == "RUST_LOG"
            {
                command.env_remove(key);
            }
        }

        command
            .args(["--exact", "scenarios::service_process", "--nocapture"])
            .current_dir(path)
            .stdout(Stdio::null())
            .stderr(fs::File::create(path.join("stderr")).unwrap())
            .env(PROBE, case)
            .env("KELSON__APP__NAME", "orders")
            .env("KELSON__SHOP__ORDERS", "42")
            .env("KELSON__SHOP__TYPO", "ignored")
            .env("KELSON__UNKNOWN__NAME", "ignored");

        configure(&mut command);

        Self {
            case,
            directory,
            child: command.spawn().unwrap(),
            start: Instant::now(),
            #[cfg(unix)]
            _unread: None,
        }
    }

    // Uses the shell's built-in `kill`, because minimal images may not install a
    // `kill` executable.
    #[cfg(unix)]
    pub fn send_signal(&self, signal: &str) {
        let status = Command::new("sh")
            .args([
                "-c",
                "kill \"$0\" \"$1\"",
                signal,
                &self.child.id().to_string(),
            ])
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[cfg(unix)]
    pub fn wait_for(&mut self, marker: &str) {
        while !self.directory.path().join(marker).is_file() {
            if let Some(status) = self.poll(marker) {
                assert!(
                    self.directory.path().join(marker).is_file(),
                    "missing {marker} in {}",
                    self.diagnostics(status)
                );
                return;
            }

            thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn finish(&mut self, expected: i32) {
        let status = loop {
            if let Some(status) = self.poll("exit") {
                break status;
            }

            thread::sleep(Duration::from_millis(10));
        };

        assert_eq!(
            status.code(),
            Some(expected),
            "{}",
            self.diagnostics(status)
        );
        if expected == 0 {
            assert!(
                self.directory.path().join("done").is_file(),
                "missing done in {}",
                self.diagnostics(status)
            );
        }
    }

    fn poll(&mut self, waiting_for: &str) -> Option<ExitStatus> {
        let status = self.child.try_wait().unwrap();
        if status.is_none() && self.start.elapsed() >= LIMIT {
            let _ = self.child.kill();
            let status = self.child.wait().unwrap();
            panic!(
                "timeout waiting for {waiting_for} in {}",
                self.diagnostics(status)
            );
        }

        status
    }

    pub fn stderr(&self) -> String {
        fs::read_to_string(self.directory.path().join("stderr")).unwrap()
    }

    fn diagnostics(&self, status: ExitStatus) -> String {
        format!("{} ({status}): {}", self.case, self.stderr())
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(unix)]
fn full_pipe() -> (io::PipeReader, io::PipeWriter) {
    use std::io::{ErrorKind, Write, pipe};

    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

    let (reader, mut writer) = pipe().unwrap();
    let flags = fcntl_getfl(&writer).unwrap();
    fcntl_setfl(&writer, flags | OFlags::NONBLOCK).unwrap();
    let error = loop {
        if let Err(error) = writer.write_all(&[b'.'; 4096]) {
            break error;
        }
    };

    assert_eq!(error.kind(), ErrorKind::WouldBlock);
    fcntl_setfl(&writer, flags).unwrap();

    (reader, writer)
}
