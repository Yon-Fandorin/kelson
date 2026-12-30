mod methods;
mod server;

use std::{
    fmt::Display,
    io::{self, Write},
    process::ExitCode,
    sync::mpsc,
    thread,
    time::Duration,
};

use kelson::{App, RunError};

use crate::server::{Listen, run};

/// Starts the local app and reports its exit status.
#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let result = App::new(env!("CARGO_PKG_NAME"))
        .config_section::<Listen>("listen")
        .run_with(run)
        .await;

    match result {
        Ok(()) => ExitCode::SUCCESS,
        // Report the error directly because forced shutdown skips the log flush.
        Err(error @ RunError::Forced) => {
            report(error);
            std::process::exit(130)
        }
        // App emits a timeout event while telemetry is active.
        Err(RunError::TimedOut) => ExitCode::FAILURE,
        Err(error) => {
            report(error);
            ExitCode::FAILURE
        }
    }
}

// A parent waiting for our exit may have stopped reading stderr.
fn report(error: impl Display + Send + 'static) {
    const REPORT_LIMIT: Duration = Duration::from_millis(250);

    let (done, wait) = mpsc::channel();
    let writer = thread::Builder::new().spawn(move || {
        let _ = writeln!(io::stderr().lock(), "{error}");
        let _ = done.send(());
    });
    if writer.is_ok() {
        let _ = wait.recv_timeout(REPORT_LIMIT);
    }
}

#[cfg(test)]
kelson_error::assert_unique_codes!();
