//! Isolates runtime tests in child processes and builds inputs without external settings.

use std::{env, process::Command, thread};

use super::startup::Inputs;
use crate::settings::{Registry, defaults};

// A test that installs the global subscriber or can abort the process runs its body alone in a
// child process. Returns `true` there, and `false` in the parent once the child has passed.
pub fn in_child_process() -> bool {
    const CHILD: &str = "TEST_CHILD_PROCESS";
    if env::var_os(CHILD).is_some() {
        return true;
    }

    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args(["--exact", thread::current().name().unwrap()])
        .env(CHILD, "1");
    for (key, _) in env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("OTEL_") {
            command.env_remove(key);
        }
    }

    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    // A name that matches no test also exits successfully.
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{output:?}"
    );

    false
}

// Ignore the files and environment of the test process.
pub fn inputs() -> Inputs {
    Inputs {
        config: defaults("shop".to_owned())
            .without_files()
            .without_environment(),
        registry: Registry::default(),
        layers: Vec::new(),
    }
}
