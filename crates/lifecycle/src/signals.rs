//! Listens for the signals that ask a process to stop.

use std::io;

#[cfg(unix)]
use tokio::signal::unix::{Signal, SignalKind, signal};
#[cfg(windows)]
use tokio::signal::windows::{CtrlBreak, CtrlC, ctrl_break, ctrl_c};

/// Listeners for the signals that ask a process to stop: SIGINT and SIGTERM on Unix, and
/// Ctrl+C and Ctrl+Break on Windows.
///
/// ```no_run
/// use kelson_lifecycle::Signals;
///
/// #[tokio::main(flavor = "current_thread")]
/// async fn main() -> std::io::Result<()> {
///     // Listen first, so that a signal sent during startup is not lost.
///     let mut signals = Signals::listen()?;
///     // Start the service here.
///     signals.next().await;
///     // Shut the service down here.
///
///     Ok(())
/// }
/// ```
#[derive(Debug)]
#[must_use = "a signal is seen only by awaiting `next`"]
pub struct Signals {
    #[cfg(unix)]
    interrupt: Signal,
    #[cfg(unix)]
    terminate: Signal,
    #[cfg(windows)]
    interrupt: CtrlC,
    #[cfg(windows)]
    terminate: CtrlBreak,
}

impl Signals {
    /// Starts listening for both signals.
    ///
    /// The listeners are registered when this returns, so call it before slow startup work.
    /// A signal that arrives before [`next`](Self::next) is awaited is kept for it.
    ///
    /// Registering replaces the default action of a signal, which ends the process. On
    /// Unix, the default does not come back for the rest of the process, even after this
    /// value is dropped. On Windows, if no listener for an event remains, Tokio passes
    /// it to the next handler, which by default ends the process.
    ///
    /// # Errors
    ///
    /// Returns an error if a listener cannot be registered. A listener registered before
    /// the failure stays in place.
    ///
    /// # Panics
    ///
    /// On Unix, panics outside a Tokio runtime and in a runtime without I/O enabled.
    pub fn listen() -> io::Result<Self> {
        #[cfg(unix)]
        let (interrupt, terminate) = (
            signal(SignalKind::interrupt())?,
            signal(SignalKind::terminate())?,
        );
        #[cfg(windows)]
        let (interrupt, terminate) = (ctrl_c()?, ctrl_break()?);

        Ok(Self {
            interrupt,
            terminate,
        })
    }

    /// Waits for the next signal of either kind.
    ///
    /// Call it again to wait for a second signal. The two kinds are kept apart. Signals of the
    /// same kind that arrive before `next` takes the first one count as one, regardless
    /// of how far apart they arrive.
    ///
    /// # Cancel safety
    ///
    /// This method is cancel safe. If another branch of `tokio::select!` completes first,
    /// no signal is lost.
    pub async fn next(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {},
            _ = self.terminate.recv() => {},
        }
    }
}
