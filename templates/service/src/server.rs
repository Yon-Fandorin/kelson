use std::{net::SocketAddr, path::PathBuf};

use kelson::{Context, TaskError, config::validator::Validate, http::Http};
use kelson_message::{Dispatcher, SqliteStore};
use serde::Deserialize;
use tokio::net::TcpListener;

use crate::{
    jobs::{BuildReport, Reports},
    routes::routes,
};

/// Loopback address for HTTP requests.
#[derive(Deserialize, Validate)]
#[validate(crate = "kelson::config::validator")]
pub struct Listen {
    http: SocketAddr,
}

/// Private directory for the SQLite journal.
#[derive(Deserialize, Validate)]
#[validate(crate = "kelson::config::validator")]
pub struct Journal {
    dir: PathBuf,
}

/// Binds the listener and starts a worker that waits for the app to be ready.
///
/// # Errors
///
/// Returns an error if the settings, listener, journal or worker cannot be prepared.
pub async fn prepare(cx: Context) -> Result<(Http, TcpListener), TaskError> {
    let address = cx.config::<Listen>()?.http;
    if !address.ip().is_loopback() {
        return Err("listen.http must be a loopback address".into());
    }

    let listener = TcpListener::bind(address)
        .await
        .map_err(|error| format!("cannot bind {address}: {error}. Check listen.http"))?;

    let mut jobs = Dispatcher::new(cx.name());
    jobs.lifecycle(cx.lifecycle().clone())?;
    jobs.journal(SqliteStore::open(&cx.config::<Journal>()?.dir).await?)?;
    jobs.handle::<BuildReport>(Reports)?;

    let worker = jobs.worker().await?;
    cx.spawn("jobs", async move { worker.run().await });

    Ok((Http::new(routes(jobs)).local_only(), listener))
}
