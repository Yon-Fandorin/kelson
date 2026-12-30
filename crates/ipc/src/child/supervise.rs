//! Reaps the direct child independently of the application reading its output.

use std::{io, pin::pin, process::ExitStatus, sync::Arc, time::Duration};

#[cfg(unix)]
use rustix::process::Signal;
use tokio::{
    io::{AsyncRead, copy, sink},
    sync::oneshot,
    task::JoinHandle,
    time::timeout,
};

use super::{pipes::Output, process::Process};

#[derive(Debug)]
pub enum Supervisor {
    Running(JoinHandle<io::Result<ExitStatus>>),
    Finished(Result<ExitStatus, Arc<io::Error>>),
}

impl Supervisor {
    pub fn start(process: Process, returned: oneshot::Receiver<Output>, limit: Duration) -> Self {
        Self::Running(tokio::spawn(supervise(
            process,
            Process::wait,
            returned,
            async move |process, output| stop(process, output, limit).await,
        )))
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        // Await the handle by reference so cancelling a wait leaves it in place.
        let result = match self {
            Self::Running(task) => {
                let result = task
                    .await
                    .map_err(io::Error::from)
                    .flatten()
                    .map_err(Arc::new);
                *self = Self::Finished(result.clone());

                result
            },
            Self::Finished(result) => result.clone(),
        };

        result.map_err(|error| match error.raw_os_error() {
            Some(code) => io::Error::from_raw_os_error(code),
            None => io::Error::new(error.kind(), error),
        })
    }
}

// A completed wait takes precedence even on failure. Dropping the process
// releases its OS handles while the caller may still be reading stdout.
async fn supervise<C>(
    mut process: C,
    wait: impl AsyncFnOnce(&mut C) -> io::Result<ExitStatus>,
    returned: oneshot::Receiver<Output>,
    on_release: impl AsyncFnOnce(C, Output) -> io::Result<ExitStatus>,
) -> io::Result<ExitStatus> {
    tokio::select! {
        biased;
        status = wait(&mut process) => status,
        output = returned => on_release(process, output.map_err(io::Error::other)?).await,
    }
}

async fn stop(process: Process, output: Output, limit: Duration) -> io::Result<ExitStatus> {
    let limit = if output.immediate {
        Duration::ZERO
    } else {
        limit
    };
    let mut exit = pin!(wait_then_kill(process, limit));
    let drain = async {
        tokio::join!(discard(output.stdout), async {
            if let Some(stderr) = output.stderr {
                discard(stderr).await;
            }
        });
    };

    // A descendant can hold a pipe open after the direct child exits.
    tokio::select! {
        biased;
        status = &mut exit => status,
        () = drain => exit.await,
    }
}

async fn wait_then_kill(mut process: Process, limit: Duration) -> io::Result<ExitStatus> {
    if !limit.is_zero() {
        if let Ok(status) = timeout(limit, process.wait()).await {
            return status;
        }

        #[cfg(unix)]
        if process.signal(Signal::TERM)
            && let Ok(status) = timeout(limit, process.wait()).await
        {
            return status;
        }
    }

    process.start_kill()?;

    process.wait().await
}

async fn discard(mut output: impl AsyncRead + Unpin) {
    let _ = copy(&mut output, &mut sink()).await;
}

#[cfg(test)]
mod tests;
