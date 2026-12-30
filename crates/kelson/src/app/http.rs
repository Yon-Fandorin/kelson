use std::net::SocketAddr;

use kelson_config::validator::Validate;
use kelson_http::Http;
use serde::Deserialize;

use super::{builder::App, error::RunError};

/// Application configured to serve a single HTTP router.
#[derive(Debug)]
#[must_use]
pub struct HttpApp {
    app: App,
    http: Http,
}

impl App {
    /// Returns an [`HttpApp`] that serves an axum router or a configured [`Http`] as its
    /// service task when run.
    ///
    /// Register custom configuration sections first. This reserves `listen`
    /// and requires `listen.http` to be an explicit IP address and port.
    pub fn http(self, routes: impl Into<Http>) -> HttpApp {
        HttpApp {
            app: self.config_section::<Listen>("listen"),
            http: routes.into(),
        }
    }
}

impl HttpApp {
    /// Runs the HTTP service with the shutdown policy of [`App::run_with`].
    ///
    /// # Errors
    ///
    /// Returns startup and shutdown errors, or [`RunError::Task`] if
    /// HTTP listener setup fails. `kelson-http` handles individual connection
    /// errors and keeps serving.
    ///
    /// # Panics
    ///
    /// Requires a Tokio runtime with I/O and time enabled.
    pub async fn run(self) -> Result<(), RunError> {
        self.app
            .run_with(move |context| async move {
                let listen = context.config::<Listen>()?;
                self.http
                    .serve(listen.http, context.lifecycle().clone())
                    .await?;

                Ok(())
            })
            .await
    }
}

#[derive(Deserialize, Validate)]
#[validate(crate = "kelson_config::validator")]
struct Listen {
    http: SocketAddr,
}
