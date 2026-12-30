//! Runs one test body in a process of its own and collects what it left behind.

use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
};

use kelson_telemetry::{Config, Error, Format, Handle};
use serde_json::Value;
use tempfile::TempDir;

use super::support::{self, LIMIT};

const PROBE: &str = "KELSON_LAYER_TEST";

// What a probe left behind.
pub struct Output {
    pub stderr: String,
    directory: TempDir,
}

impl Output {
    pub fn read(&self, file: &str) -> String {
        fs::read_to_string(self.directory.path().join(file)).unwrap()
    }

    pub fn lines(&self, name: &str) -> Vec<String> {
        self.read(&format!("{name}.log"))
            .lines()
            .map(str::to_owned)
            .collect()
    }

    // Returns the messages of the JSON events on standard error.
    pub fn messages(&self) -> Vec<String> {
        self.stderr
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect(line))
            .map(|event| event["fields"]["message"].as_str().unwrap().to_owned())
            .collect()
    }
}

pub fn json() -> Config {
    Config::default().format(Format::Json)
}

// Runs `emit` in a process of its own, because a process has one global subscriber. Returns what
// it left behind, or `None` inside that process.
pub fn in_probe(test: &str, emit: impl FnOnce() -> Result<Handle, Error>) -> Option<Output> {
    if env::var(PROBE).as_deref() == Ok(test) && Path::new("layer-probe").is_file() {
        let handle = emit().unwrap();
        assert!(handle.flush_stderr(LIMIT));
        fs::File::create_new("complete").unwrap();

        return None;
    }

    let directory = TempDir::new().unwrap();
    fs::File::create_new(directory.path().join("layer-probe")).unwrap();
    let mut command = Command::new(env::current_exe().unwrap());
    for (key, _) in env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("OTEL_")
        {
            command.env_remove(key);
        }
    }

    command
        .args(["--exact", test, "--nocapture"])
        .env(PROBE, test)
        .stdout(Stdio::null());
    let stderr = support::run(&mut command, directory.path(), test, || false);

    Some(Output { stderr, directory })
}
