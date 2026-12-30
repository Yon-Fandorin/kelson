//! Controls the direct child and its optional process group.

use std::{
    io,
    process::{ExitStatus, Stdio},
};

#[cfg(windows)]
use process_wrap::tokio::{ChildWrapper, CommandWrap, CreationFlags, JobObject, KillOnDrop};
#[cfg(unix)]
use rustix::process::{Pid, Signal, kill_process, kill_process_group};
#[cfg(not(windows))]
use tokio::process::Child;
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;

pub struct Process {
    #[cfg(not(windows))]
    process: Child,
    #[cfg(windows)]
    process: Box<dyn ChildWrapper>,
    #[cfg(unix)]
    group: bool,
}

impl Process {
    pub fn spawn(mut command: Command, group: bool) -> io::Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(unix)]
        if group {
            command.process_group(0);
        }

        #[cfg(not(windows))]
        let process = command.spawn()?;
        #[cfg(windows)]
        let process = {
            let mut command = CommandWrap::from(command);
            if group {
                command
                    .wrap(CreationFlags(CREATE_NEW_PROCESS_GROUP))
                    .wrap(KillOnDrop)
                    .wrap(JobObject);
            }

            command.spawn()?
        };

        Ok(Self {
            process,
            #[cfg(unix)]
            group,
        })
    }

    pub fn take_pipes(&mut self) -> (Option<ChildStdin>, Option<ChildStdout>, Option<ChildStderr>) {
        let process = &mut self.process;

        #[cfg(not(windows))]
        {
            (
                process.stdin.take(),
                process.stdout.take(),
                process.stderr.take(),
            )
        }

        #[cfg(windows)]
        {
            (
                process.stdin().take(),
                process.stdout().take(),
                process.stderr().take(),
            )
        }
    }

    #[cfg(not(windows))]
    fn direct(&mut self) -> &mut Child {
        &mut self.process
    }

    // Waiting on the job would also wait for descendants. Only JobObject
    // wraps the child, and a plain child returns itself from `inner_mut`.
    #[cfg(windows)]
    fn direct(&mut self) -> &mut dyn ChildWrapper {
        self.process.inner_mut()
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.direct().wait().await
    }

    #[cfg(unix)]
    pub fn signal(&self, signal: Signal) -> bool {
        // Tokio clears the ID on reap. Never cache it across a wait.
        let Some(pid) = self
            .process
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw)
        else {
            return false;
        };

        if self.group {
            kill_process_group(pid, signal).is_ok()
        } else {
            kill_process(pid, signal).is_ok()
        }
    }

    pub fn start_kill(&mut self) -> io::Result<()> {
        if self.direct().try_wait()?.is_some() {
            return Ok(());
        }

        #[cfg(unix)]
        if self.group {
            self.signal(Signal::KILL);
        }

        // The direct child may have left the group even if the group signal succeeded.
        self.process.start_kill()
    }
}

// Also stop the group if setup fails or the runtime drops the supervisor.
#[cfg(unix)]
impl Drop for Process {
    fn drop(&mut self) {
        if self.group {
            let _ = self.start_kill();
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
