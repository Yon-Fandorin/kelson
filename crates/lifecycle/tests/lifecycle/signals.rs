//! Sends real signals to a child process that listens with [`Signals`].

use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    process::{Child, ChildStderr, Command, Stdio},
    time::Duration,
};

use kelson_lifecycle::Signals;
use tokio::time;

use crate::support::poll_once;

const CASE: &str = "KELSON_LIFECYCLE_SIGNAL_CASE";
const LIMIT: Duration = Duration::from_secs(10);
// Long enough for a signal that was already sent to complete `next`.
const QUIET: Duration = Duration::from_millis(200);

#[test]
fn signals_sent_before_next_is_awaited_are_kept() {
    let mut process = Process::start("kept");
    process.wait_for("listening");
    process.send_signal("-INT");
    process.send_signal("-TERM");
    process.resume();

    process.finish();
}

#[test]
fn a_cancelled_next_loses_no_signal() {
    let mut process = Process::start("cancelled");
    process.wait_for("listening");
    process.send_signal("-TERM");
    process.resume();

    process.finish();
}

#[test]
fn dropping_the_listeners_leaves_the_default_action_replaced() {
    let mut process = Process::start("dropped");
    process.wait_for("dropped");
    process.send_signal("-INT");
    process.send_signal("-TERM");
    process.resume();

    process.finish();
}

// Runs one case when a test above starts this binary again, and does nothing otherwise.
#[tokio::test]
async fn child() {
    let Ok(case) = env::var(CASE) else {
        return;
    };

    let mut signals = Signals::listen().unwrap();
    match case.as_str() {
        "kept" => {
            report("listening");
            // Blocks the runtime, as slow startup work would.
            wait_for_parent();
            time::timeout(LIMIT, signals.next()).await.unwrap();
            time::timeout(LIMIT, signals.next()).await.unwrap();
            time::timeout(QUIET, signals.next()).await.unwrap_err();
        },
        "cancelled" => {
            report("listening");
            wait_for_parent();
            // Give Tokio time to deliver SIGTERM before the first poll.
            time::sleep(QUIET).await;
            if poll_once(signals.next()).is_pending() {
                time::timeout(LIMIT, signals.next()).await.unwrap();
            }
        },
        "dropped" => {
            drop(signals);
            report("dropped");
            // A default action would have ended this process before the parent answers.
            wait_for_parent();
        },
        _ => unreachable!(),
    }
}

// Standard error carries only these lines, because the test harness prints to standard output.
fn report(step: &str) {
    writeln!(io::stderr(), "{step}").unwrap();
}

fn wait_for_parent() {
    let mut line = String::new();
    io::stdin().read_line(&mut line).unwrap();
}

struct Process {
    child: Child,
    stderr: BufReader<ChildStderr>,
}

impl Process {
    fn start(case: &str) -> Self {
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "signals::child", "--nocapture"])
            .env(CASE, case)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());

        Self { child, stderr }
    }

    fn wait_for(&mut self, step: &str) {
        let mut line = String::new();
        self.stderr.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), step);
    }

    // Uses the shell's built-in `kill`, because minimal images may not install a
    // `kill` executable.
    fn send_signal(&self, signal: &str) {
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

    fn resume(&mut self) {
        // A child that a signal has ended cannot read this, and `finish` reports its status.
        let _ = self.child.stdin.as_mut().unwrap().write_all(b"\n");
    }

    fn finish(mut self) {
        let status = self.child.wait().unwrap();
        let stderr = io::read_to_string(&mut self.stderr).unwrap();
        assert!(status.success(), "{status}: {stderr}");
    }
}
