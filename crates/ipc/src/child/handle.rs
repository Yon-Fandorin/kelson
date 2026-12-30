use std::{io, process::ExitStatus, time::Duration};

use tokio::{
    process::{ChildStderr, ChildStdin, ChildStdout, Command},
    runtime::Handle,
    time::sleep,
};

use super::{
    pipes::{Guard, Pipes},
    process::Process,
    supervise::Supervisor,
};

pub fn start(command: Command, limit: Duration, group: bool) -> io::Result<Child> {
    Handle::try_current().map_err(io::Error::other)?;
    if !limit.is_zero() {
        // Check for a time driver before starting a process that needs it.
        drop(sleep(limit));
    }

    let mut process = Process::spawn(command, group)?;
    let (pipes, returned) = Pipes::take(&mut process)?;
    let supervisor = Supervisor::start(process, returned, limit);

    Ok(Child { pipes, supervisor })
}

/// A child's pipes and the task that waits for the direct child.
///
/// Dropping this handle starts the same cleanup as [`Self::shutdown`].
/// During panic unwinding the supervisor skips the grace period. Dropping
/// the runtime attempts immediate termination but cannot guarantee reaping.
#[derive(Debug)]
pub struct Child {
    pipes: Guard,
    supervisor: Supervisor,
}

impl Child {
    /// Takes the stderr pipe once, if the command requested one.
    ///
    /// Keep reading it alongside stdout so the child can finish writing.
    /// The supervisor drains only pipes that remain with the child.
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.pipes.take_stderr()
    }

    /// Borrows the child's stdout for reading and stdin for writing.
    ///
    /// If the child replies after EOF, call
    /// [`writer.shutdown().await`](tokio::io::AsyncWriteExt::shutdown) on the writer to close only
    /// stdin, then read the reply from stdout. A descendant can keep stdout open after the direct
    /// child has exited.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] if stderr is piped and has
    /// not been taken. Call [`Self::take_stderr`] and try again.
    pub fn io(&mut self) -> io::Result<(&mut ChildStdout, &mut ChildStdin)> {
        self.pipes.io()
    }

    /// Waits for the direct child without closing stdin or requesting shutdown.
    ///
    /// This works even before [`Self::take_stderr`]. It leaves all pipes
    /// available, including unread output. Cancelling the wait loses no status.
    /// Repeated waits and [`Self::shutdown`] return the same exit status.
    ///
    /// A child can close stdout and keep running, wait for stdin to close or
    /// block on a full pipe. Use [`tokio::time::timeout`] to bound the wait.
    ///
    /// # Errors
    ///
    /// Returns an error if waiting for the child or joining the supervisor fails.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.supervisor.wait().await
    }

    /// Closes stdin, discards unread output and returns the direct child's status.
    ///
    /// By default the supervisor stops only the direct child. It discards stdout
    /// and any stderr still in its care until the child exits. It waits three
    /// seconds by default before requesting termination. On Unix it sends
    /// SIGTERM first and waits another three seconds if the signal succeeds.
    /// See [`SpawnOptions::exit_timeout`](crate::SpawnOptions::exit_timeout) and
    /// [`SpawnOptions::process_group`](crate::SpawnOptions::process_group).
    ///
    /// A nonzero exit code or termination by signal is a status. Cancelling this
    /// future leaves the supervisor running. To keep the status, pin the future
    /// and pass a mutable reference to [`tokio::time::timeout`].
    ///
    /// # Errors
    ///
    /// Returns an error if stopping or reaping the child or joining the supervisor fails.
    pub async fn shutdown(mut self) -> io::Result<ExitStatus> {
        drop(self.pipes);

        self.supervisor.wait().await
    }
}
