mod jobs;
mod routes;
mod server;

use kelson::{App, RunError};

use crate::server::{Journal, Listen, prepare};

/// Starts the HTTP service and its job worker.
///
/// # Errors
///
/// Returns an error if startup, a task or shutdown fails.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let result = App::new(env!("CARGO_PKG_NAME"))
        .config_section::<Listen>("listen")
        .config_section::<Journal>("journal")
        .run_prepared(prepare, |cx, (http, listener)| async move {
            http.serve_with_listener(listener, cx.lifecycle().clone())
                .await?;
            Ok(())
        })
        .await;

    match result {
        Err(RunError::Forced) => std::process::exit(130),
        other => other,
    }
}

#[cfg(test)]
kelson_error::assert_unique_codes!();
