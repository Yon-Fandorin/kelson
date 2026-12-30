//! Returns the output pipes to the supervisor when the owner closes stdin.

use std::{io, thread};

use scopeguard::{ScopeGuard, guard};
use tokio::{
    process::{ChildStderr, ChildStdin, ChildStdout},
    sync::oneshot,
};

use super::process::Process;

pub type Guard = ScopeGuard<Pipes, fn(Pipes)>;

#[derive(Debug)]
pub struct Pipes {
    stdin: ChildStdin,
    stdout: ChildStdout,
    stderr: Option<ChildStderr>,
    release: oneshot::Sender<Output>,
}

#[derive(Debug)]
pub struct Output {
    pub stdout: ChildStdout,
    pub stderr: Option<ChildStderr>,
    pub immediate: bool,
}

impl Pipes {
    pub fn take(process: &mut Process) -> io::Result<(Guard, oneshot::Receiver<Output>)> {
        let (stdin, stdout, stderr) = process.take_pipes();
        let (release, returned) = oneshot::channel();
        let pipes = Self {
            stdin: stdin.ok_or_else(|| io::Error::other("missing child stdin"))?,
            stdout: stdout.ok_or_else(|| io::Error::other("missing child stdout"))?,
            stderr,
            release,
        };

        Ok((guard(pipes, Self::close), returned))
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.stderr.take()
    }

    pub fn io(&mut self) -> io::Result<(&mut ChildStdout, &mut ChildStdin)> {
        if self.stderr.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "call take_stderr() and drain the pipe before using child I/O",
            ));
        }

        Ok((&mut self.stdout, &mut self.stdin))
    }

    fn close(self) {
        drop(self.stdin);

        // If the supervisor has already reaped the child, the pipes close here.
        let _ = self.release.send(Output {
            stdout: self.stdout,
            stderr: self.stderr,
            immediate: thread::panicking(),
        });
    }
}
