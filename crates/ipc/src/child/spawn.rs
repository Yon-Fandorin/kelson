use std::{io, time::Duration};

use tokio::process::Command;

use super::handle::{self, Child};

/// Starts a supervised child with the default [`SpawnOptions`].
///
/// Replaces stdin and stdout with pipes, enables `kill_on_drop` and preserves
/// the command's stderr setting. By default stderr goes to the parent's stderr.
/// For piped stderr, call [`Child::take_stderr`] before [`Child::io`].
///
/// # Errors
///
/// Returns an error outside a Tokio runtime or if spawning or pipe setup
/// fails. On Unix, if pipe registration fails after the process starts,
/// Tokio can leave the child running without returning a handle.
///
/// # Panics
///
/// Tokio requires its I/O and time drivers to be enabled.
pub fn spawn(command: Command) -> io::Result<Child> {
    SpawnOptions::default().spawn(command)
}

/// Shutdown policy for a supervised child.
#[derive(Clone, Debug)]
pub struct SpawnOptions {
    exit_timeout: Duration,
    group: bool,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            exit_timeout: Duration::from_secs(3),
            group: false,
        }
    }
}

impl SpawnOptions {
    /// Sets how long to wait after closing stdin, three seconds by default.
    ///
    /// On Unix, the supervisor then sends SIGTERM. If that succeeds, it waits
    /// up to `limit` again. It then requests forced termination and waits for
    /// the direct child. Reaping the child can take additional time.
    /// Zero requests forced termination immediately, without a timer or SIGTERM.
    #[must_use]
    pub fn exit_timeout(mut self, limit: Duration) -> Self {
        self.exit_timeout = limit;

        self
    }

    /// Starts a new process group so shutdown can also stop descendants.
    ///
    /// On Unix this replaces the command's process group. The supervisor
    /// signals the group only until it reaps the direct child, because the
    /// group ID may be reused. Descendants can survive if the child exits
    /// early or they leave the group. Forced termination also targets the
    /// direct child even if it left the group.
    ///
    /// On Windows this replaces the command's creation flags. The supervisor
    /// starts the child suspended, assigns it to a Job Object and resumes it.
    /// When the direct child exits, closing the job stops the other members.
    ///
    /// The new group does not receive Ctrl+C directly from the terminal.
    #[cfg(any(unix, windows))]
    #[must_use]
    pub fn process_group(mut self) -> Self {
        self.group = true;

        self
    }

    /// Starts a child with the same pipe settings as [`spawn`](crate::spawn).
    ///
    /// # Errors
    ///
    /// Returns the errors of [`spawn`](crate::spawn). On Windows, setting up
    /// the job or resuming a suspended child can also fail.
    ///
    /// # Panics
    ///
    /// Tokio requires its I/O driver and, unless the [exit timeout](Self::exit_timeout)
    /// is zero, its time driver.
    pub fn spawn(self, command: Command) -> io::Result<Child> {
        handle::start(command, self.exit_timeout, self.group)
    }
}
