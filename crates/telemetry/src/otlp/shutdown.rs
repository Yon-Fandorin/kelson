//! Stops the three providers within one shared deadline.

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use opentelemetry_sdk::{logs::SdkLoggerProvider, trace::SdkTracerProvider};

use super::meters::Meters;

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

// Error messages spell out `SHUTDOWN_TIMEOUT` with this text.
pub const SHUTDOWN_TIMEOUT_TEXT: &str = "ten seconds";

#[derive(Clone, Copy)]
pub enum ShutdownFailure {
    Provider(&'static str),
    Timeout,
}

pub fn stop_workers(
    traces: &SdkTracerProvider,
    logs: &SdkLoggerProvider,
    meters: &Meters,
) -> Result<(), ShutdownFailure> {
    // SDK timeouts do not cover every metric callback. Bound the caller's
    // wait even when a provider never returns.
    let start = Instant::now();
    let (sender, receiver) = mpsc::channel();
    let traces = traces.clone();
    let logs = logs.clone();
    let meters = meters.clone();

    stop(&sender, "traces", move || {
        traces.shutdown_with_timeout(SHUTDOWN_TIMEOUT).is_ok()
    });
    stop(&sender, "logs", move || {
        logs.shutdown_with_timeout(SHUTDOWN_TIMEOUT).is_ok()
    });
    stop(&sender, "metrics", move || {
        // A stopped reader still owns observable callbacks. Release
        // the provider here so the global subscriber cannot retain them.
        meters
            .take()
            .is_some_and(|p| p.shutdown_with_timeout(SHUTDOWN_TIMEOUT).is_ok())
    });
    drop(sender);

    let mut result = Ok(());
    for _ in 0..3 {
        let remaining = SHUTDOWN_TIMEOUT.saturating_sub(start.elapsed());
        match receiver.recv_timeout(remaining) {
            Ok(Ok(())) => {},
            Ok(Err(signal)) if result.is_ok() => result = Err(ShutdownFailure::Provider(signal)),
            Ok(Err(_)) => {},
            Err(mpsc::RecvTimeoutError::Timeout) => return Err(ShutdownFailure::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(ShutdownFailure::Provider("worker"));
            },
        }
    }

    result
}

fn stop(
    sender: &mpsc::Sender<Result<(), &'static str>>,
    signal: &'static str,
    shutdown: impl FnOnce() -> bool + Send + 'static,
) {
    let done = sender.clone();
    let worker = thread::Builder::new().spawn(move || {
        let result = if shutdown() { Ok(()) } else { Err(signal) };
        let _ = done.send(result);
    });
    if worker.is_err() {
        let _ = sender.send(Err(signal));
    }
}
