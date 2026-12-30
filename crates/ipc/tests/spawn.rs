//! Checks the runtime requirement before creating a child.

use std::io;

use kelson_ipc::spawn;
use tokio::process::Command;

#[test]
fn spawning_outside_a_runtime_returns_an_error() {
    // The program does not exist, so no process starts even if the check is lost.
    let error = spawn(Command::new("kelson-no-such-program")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other, "{error}");
}
