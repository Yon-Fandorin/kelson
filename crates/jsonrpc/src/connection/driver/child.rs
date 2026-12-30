//! Drives the child's pipes and reports its exit independently of stdout reaching EOF.

use std::{
    future::poll_fn,
    io,
    pin::{Pin, pin},
    process::ExitStatus,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf, copy, sink},
    process::ChildStderr,
    sync::{mpsc, watch},
};

use super::Driver;
use crate::{connection::inspect::LineInspector, ipc::Child};

#[derive(Clone)]
pub struct ChildStatus(Result<ExitStatus, Arc<io::Error>>);

impl ChildStatus {
    pub fn result(&self) -> io::Result<ExitStatus> {
        self.0.clone().map_err(|error| match error.raw_os_error() {
            Some(code) => io::Error::from_raw_os_error(code),
            None => io::Error::new(error.kind(), error),
        })
    }
}

impl Driver {
    pub async fn child(
        self,
        child: Child,
        allow_missing_jsonrpc: bool,
        inspect: LineInspector,
        mut released: mpsc::Receiver<ChildStderr>,
        status: watch::Sender<Option<ChildStatus>>,
    ) -> io::Result<ExitStatus> {
        let child = Mutex::new(child);
        let pipes = Pipes(&child);
        let drive = self.ndjson(pipes, pipes, allow_missing_jsonrpc, inspect);
        let wait = poll_fn(|cx| {
            let mut child = pipes.borrow();
            pin!(child.wait()).poll(cx)
        });
        observe_exit(wait, drive, &status).await;

        // Returning the pipes closes stdin and starts the supervisor's grace period.
        // The handle can still give us stderr after the connection has failed.
        let child = child.into_inner().unwrap_or_else(PoisonError::into_inner);
        let mut shutdown = pin!(child.shutdown());
        let drain = async {
            if let Some(mut stderr) = released.recv().await {
                let _ = copy(&mut stderr, &mut sink()).await;
            }
        };

        let result = tokio::select! {
            biased;
            result = &mut shutdown => result,
            () = drain => shutdown.await,
        };
        if status.borrow().is_none() {
            let exit = ChildStatus(result.map_err(Arc::new));
            status.send_replace(Some(exit.clone()));

            return exit.result();
        }

        result
    }
}

// A descendant can hold stdout open, and even a failed wait can leave replies in the pipe.
async fn observe_exit(
    wait: impl Future<Output = io::Result<ExitStatus>>,
    drive: impl Future<Output = ()>,
    status: &watch::Sender<Option<ChildStatus>>,
) {
    let mut drive = pin!(drive);

    tokio::select! {
        biased;
        result = wait => {
            status.send_replace(Some(ChildStatus(result.map_err(Arc::new))));
            drive.await;
        },
        () = &mut drive => {},
    }
}

// Only this task polls the pipes and the cancellation-safe wait. Each borrow ends before
// the next poll, so waiting for the child never blocks either direction of the transport.
#[derive(Clone, Copy)]
struct Pipes<'a>(&'a Mutex<Child>);

impl Pipes<'_> {
    fn borrow(&self) -> MutexGuard<'_, Child> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl AsyncRead for Pipes<'_> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(self.borrow().io()?.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for Pipes<'_> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(self.borrow().io()?.1).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.borrow().io()?.1).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.borrow().io()?.1).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests;
