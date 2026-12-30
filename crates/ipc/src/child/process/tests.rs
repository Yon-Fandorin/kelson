use std::os::unix::process::ExitStatusExt;

use rustix::process::Signal;
use tokio::process::Command;

use super::Process;

#[tokio::test]
async fn signal_uses_only_an_unreaped_child_id() {
    let mut command = Command::new("sleep");
    command.arg("30");
    let mut child = Process::spawn(command, true).unwrap();

    assert!(child.signal(Signal::TERM));
    let status = child.wait().await.unwrap();
    assert_eq!(status.signal(), Some(Signal::TERM.as_raw()));
    // Another process may have the reaped child's ID by now.
    assert!(!child.signal(Signal::TERM));
}
