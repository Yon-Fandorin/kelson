//! Writes formatted events to standard error on a dedicated thread, so a
//! blocked pipe cannot stall the threads that log, as `tracing-appender`
//! and Logback's `AsyncAppender` do.

use std::{
    io::{self, Write},
    sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    thread,
    time::Duration,
};

// The queue holds at most this many write and flush requests for the thread.
// When the queue is full, new events are dropped whatever their level.
const CAPACITY: usize = 1024;

// Sender that queues requests for the thread. The thread stops once every sender, the
// subscriber's included, is gone.
#[derive(Clone)]
pub struct Stderr {
    queue: SyncSender<Request>,
}

enum Request {
    Write(Vec<u8>),
    Flush(SyncSender<()>),
}

impl Stderr {
    pub fn start() -> io::Result<Self> {
        let (queue, requests) = sync_channel(CAPACITY);
        thread::Builder::new()
            .name("kelson-stderr".into())
            .spawn(move || write_all(&requests))?;

        Ok(Self { queue })
    }

    pub fn enqueue(&self, bytes: &[u8]) {
        // A full queue drops the event rather than wait for the pipe.
        let _ = self.queue.try_send(Request::Write(bytes.to_vec()));
    }

    // Waits until the thread has handled the events queued before this call,
    // or `timeout` elapses. A full queue or a stopped thread fails at once.
    pub fn flush(&self, timeout: Duration) -> bool {
        if timeout.is_zero() {
            return false;
        }

        let (done, wait) = sync_channel(1);
        match self.queue.try_send(Request::Flush(done)) {
            Ok(()) => wait.recv_timeout(timeout).is_ok(),
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }
}

// Write failures are not logged: logging them would queue more output for
// the same stream.
fn write_all(requests: &Receiver<Request>) {
    let mut stderr = io::stderr();
    for request in requests {
        match request {
            Request::Write(bytes) => {
                let _ = stderr.write_all(&bytes);
            },
            Request::Flush(done) => {
                let _ = stderr.flush();
                let _ = done.send(());
            },
        }
    }
}

#[cfg(test)]
mod tests;
