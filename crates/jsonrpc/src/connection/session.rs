use std::{io, process::ExitStatus, sync::Arc};

use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
#[cfg(all(
    feature = "ipc",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use tokio::{process::ChildStderr, sync::watch};

#[cfg(feature = "websocket")]
use super::close::{self, Close};
#[cfg(all(
    feature = "ipc",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use super::driver::ChildStatus;
use super::{
    Limits, Link, ReplyMode, SentRequest, budget::Queued, driver::Driver, routes::Shared,
    worker::Worker,
};
use crate::{ConnectionError, Disconnect, Incoming, Message, RawJson, TryRecvError};

// Encoded messages that can wait for the transport before senders wait for room.
const OUTGOING_CAPACITY: usize = 32;

pub struct Session {
    link: Link,
    receive_buffer_capacity: usize,
    incoming: AsyncMutex<mpsc::Receiver<Queued<Incoming>>>,
    worker: Worker,
    #[cfg(feature = "websocket")]
    pub close_request: Option<mpsc::Sender<Close>>,
    // Piped stderr of a spawned child until the application takes it.
    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    stderr: Option<UntakenStderr>,
    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    pub child_status: Option<watch::Receiver<Option<ChildStatus>>>,
}

#[cfg(all(
    feature = "ipc",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
struct UntakenStderr {
    pipe: ChildStderr,
    // Gives the pipe to the worker, which drains it while the child exits. A one-shot sender
    // here would make the connection lose `UnwindSafe`.
    release: mpsc::Sender<ChildStderr>,
}

impl Session {
    // Creates the queues of a connection and its driver. `run` takes the driver and returns what
    // `shutdown` waits for, along with anything else that the caller wants back.
    pub fn assemble<T>(limits: Limits, run: impl FnOnce(Driver) -> (Worker, T)) -> (Self, T) {
        let shared = Arc::new(Shared::new(limits));
        let (incoming_tx, incoming) = mpsc::channel(limits.receive_buffer_capacity);
        let (outgoing, outgoing_rx) = mpsc::channel(OUTGOING_CAPACITY);
        let (unread, unread_rx) = mpsc::unbounded_channel();
        let driver = Driver::new(shared.clone(), limits, incoming_tx, outgoing_rx, unread_rx);
        let link = Link {
            shared,
            limit: limits.message,
            outgoing,
            unread,
        };
        let (worker, rest) = run(driver);
        let connection = Self {
            link,
            receive_buffer_capacity: limits.receive_buffer_capacity,
            incoming: AsyncMutex::new(incoming),
            worker,
            #[cfg(feature = "websocket")]
            close_request: None,
            #[cfg(all(
                feature = "ipc",
                not(all(target_arch = "wasm32", target_os = "unknown"))
            ))]
            stderr: None,
            #[cfg(all(
                feature = "ipc",
                not(all(target_arch = "wasm32", target_os = "unknown"))
            ))]
            child_status: None,
        };

        (connection, rest)
    }

    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    pub fn hold_stderr(&mut self, pipe: ChildStderr, release: mpsc::Sender<ChildStderr>) {
        self.stderr = Some(UntakenStderr { pipe, release });
    }

    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.stderr.take().map(|stderr| stderr.pipe)
    }

    // A child whose stderr nobody reads can block before it reads a request or answers one.
    pub fn check_stderr_taken(&self) -> Result<(), ConnectionError> {
        #[cfg(all(
            feature = "ipc",
            not(all(target_arch = "wasm32", target_os = "unknown"))
        ))]
        if self.stderr.is_some() {
            return Err(ConnectionError::StderrNotTaken);
        }

        Ok(())
    }

    // Returns the error that a send would report before it looks at its message.
    pub fn check_open(&self) -> Result<(), ConnectionError> {
        self.check_stderr_taken()?;

        self.link.shared.check_open()
    }

    pub async fn send(&self, message: Message) -> Result<(), ConnectionError> {
        self.check_stderr_taken()?;

        self.link.send(message).await
    }

    pub async fn request(
        &self,
        method: &str,
        params: Option<RawJson>,
        mode: ReplyMode,
    ) -> Result<RawJson, ConnectionError> {
        self.check_stderr_taken()?;

        self.link.request(method, params, mode).await
    }

    pub async fn send_request(
        &self,
        method: &str,
        params: Option<RawJson>,
        mode: ReplyMode,
    ) -> Result<SentRequest, ConnectionError> {
        self.check_stderr_taken()?;

        self.link.send_request(method, params, mode).await
    }

    // Returns the queue for what one call stream gets before its reply.
    pub fn stream_channel(
        &self,
    ) -> (
        mpsc::Sender<Queued<Incoming>>,
        mpsc::Receiver<Queued<Incoming>>,
    ) {
        mpsc::channel(self.receive_buffer_capacity)
    }

    pub async fn on_disconnect(&self) -> Disconnect {
        self.link.shared.on_disconnect().await
    }

    pub async fn recv(&self) -> Result<Incoming, ConnectionError> {
        self.start_receiving()?;

        self.incoming
            .lock()
            .await
            .recv()
            .await
            .map(Queued::into_item)
            .ok_or_else(|| self.link.failure())
    }

    pub fn try_recv(&self) -> Result<Incoming, TryRecvError> {
        self.start_receiving()?;
        let mut incoming = self.incoming.try_lock().map_err(|_| TryRecvError::Empty)?;

        match incoming.try_recv() {
            Ok(message) => Ok(message.into_item()),
            Err(mpsc::error::TryRecvError::Empty) => Err(TryRecvError::Empty),
            Err(mpsc::error::TryRecvError::Disconnected) => Err(self.link.failure().into()),
        }
    }

    fn start_receiving(&self) -> Result<(), ConnectionError> {
        self.check_stderr_taken()?;

        self.link.shared.start_receiving();

        Ok(())
    }

    pub fn enable_extensions(&self) {
        self.link.shared.enable_extensions();
    }

    pub fn negotiated(&self) -> bool {
        self.link.shared.negotiated()
    }

    // Installs the event route and returns it with the link that the subscription sends through.
    pub fn subscribe(
        &self,
        resuming: bool,
    ) -> Result<(Link, mpsc::Receiver<Queued<Value>>), ConnectionError> {
        // Refuse before anything is installed, since abandoning a resume closes the connection.
        self.check_stderr_taken()?;
        let events = self.link.shared.subscribe(resuming)?;

        Ok((self.link.clone(), events))
    }

    #[cfg(feature = "websocket")]
    pub async fn close_with(self, code: u16, reason: &str) -> Result<(), ConnectionError> {
        // Keep the connection alive until the reply so cancellation follows the usual drop path.
        close::request(&self.link, self.close_request.as_ref(), code, reason).await
    }

    #[cfg(all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ))]
    pub async fn wait_child(&self) -> io::Result<Option<ExitStatus>> {
        let Some(mut receiver) = self.child_status.clone() else {
            return Ok(None);
        };

        loop {
            if let Some(status) = receiver.borrow_and_update().as_ref() {
                return status.result().map(Some);
            }

            receiver.changed().await.map_err(io::Error::other)?;
        }
    }

    pub async fn shutdown(mut self) -> io::Result<Option<ExitStatus>> {
        self.close();

        self.worker.join().await
    }

    // Stops for good. The application can no longer take stderr, so the worker gets it.
    fn close(&mut self) {
        #[cfg(all(
            feature = "ipc",
            not(all(target_arch = "wasm32", target_os = "unknown"))
        ))]
        if let Some(UntakenStderr { pipe, release }) = self.stderr.take() {
            // The channel gets only this pipe, so it has room. A worker that has finished has no
            // child left to drain the pipe for.
            let _ = release.try_send(pipe);
        }

        // Cancelling close_with must stop the driver even after the calls have ended.
        self.link.shared.close(ConnectionError::Closed);
        self.link.shared.stop.notify_one();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}
