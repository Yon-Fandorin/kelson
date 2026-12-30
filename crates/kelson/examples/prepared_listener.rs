//! Binds a loopback listener before the service becomes ready.
//!
//! Run `cargo run -p kelson --features http --example prepared_listener`.
//! Copy the logged `curl` command into another terminal to check readiness.
//! Press Ctrl+C to stop the service.

use std::process;

use kelson::{
    App, RunError,
    http::{Http, axum::Router},
};
use tokio::net::TcpListener;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let result = App::new("shop")
        .run_prepared(
            |_| async {
                let listener = TcpListener::bind("127.0.0.1:0").await?;
                let address = listener.local_addr()?;

                Ok((listener, address))
            },
            |cx, (listener, address)| async move {
                tracing::info!("curl -i http://{address}/health/ready");
                Http::new(Router::new())
                    .local_only()
                    .serve_with_listener(listener, cx.lifecycle().clone())
                    .await?;

                Ok(())
            },
        )
        .await;

    match result {
        Err(RunError::Forced) => process::exit(130),
        other => other,
    }
}
