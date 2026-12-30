#[cfg(any(
    all(test, feature = "io"),
    all(target_arch = "wasm32", target_os = "unknown")
))]
use std::convert::Infallible;
use std::{io, process::ExitStatus};

#[cfg(any(
    all(test, feature = "io"),
    all(target_arch = "wasm32", target_os = "unknown")
))]
use tokio::sync::mpsc;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use tokio::{runtime::Handle, task::JoinHandle};

use super::{Limits, Session, driver::Driver};

// What runs the driver, and what `shutdown` waits for.
pub enum Worker {
    // A task on the Tokio runtime, which also waits for an attached child.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    Task(JoinHandle<io::Result<Option<ExitStatus>>>),
    // A driver on the browser event loop or a test executor. The channel closes once the driver
    // and its transport are gone.
    #[cfg(any(
        all(test, feature = "io"),
        all(target_arch = "wasm32", target_os = "unknown")
    ))]
    Application(mpsc::Receiver<Infallible>),
}

impl Session {
    // Starts a connection whose driver runs on the Tokio runtime.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub fn start<F, Fut>(runtime: &Handle, limits: Limits, run: F) -> Self
    where
        F: FnOnce(Driver) -> Fut,
        Fut: Future<Output = io::Result<Option<ExitStatus>>> + Send + 'static,
    {
        let (connection, ()) = Self::assemble(limits, |driver| {
            (Worker::Task(runtime.spawn(run(driver))), ())
        });

        connection
    }

    // Returns a connection and the future of its driver, which the local executor runs. The future
    // that `run` returns releases the transport when it ends or is dropped, and `shutdown` waits
    // for that.
    #[cfg(any(
        all(test, feature = "io"),
        all(target_arch = "wasm32", target_os = "unknown")
    ))]
    pub fn detached<F, Fut>(limits: Limits, run: F) -> (Self, impl Future<Output = ()>)
    where
        F: FnOnce(Driver) -> Fut,
        Fut: Future<Output = ()>,
    {
        let (alive, ended) = mpsc::channel::<Infallible>(1);

        Self::assemble(limits, |driver| {
            // A tuple drops its fields in order, so even a future that is never polled drops the
            // driver and its transport before the sender that reports their end.
            let parts = (run(driver), alive);
            let future = async move {
                // The braces capture the tuple as a whole, which keeps its drop order.
                let (drive, _alive) = { parts };
                drive.await;
            };

            (Worker::Application(ended), future)
        })
    }
}

impl Worker {
    pub async fn join(&mut self) -> io::Result<Option<ExitStatus>> {
        match self {
            #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
            Worker::Task(task) => task.await?,
            #[cfg(any(
                all(test, feature = "io"),
                all(target_arch = "wasm32", target_os = "unknown")
            ))]
            Worker::Application(ended) => {
                // Nothing is ever sent, so this returns once the sender is gone.
                let _ = ended.recv().await;

                Ok(None)
            },
        }
    }
}
