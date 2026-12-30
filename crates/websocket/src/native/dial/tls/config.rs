//! Says where the TLS configuration of a connection comes from.

use std::{error::Error, fmt, sync::Arc};

use rustls::ClientConfig;
#[cfg(feature = "tls")]
use tokio::task;

// The TLS configuration of a connector, ready or still to be built.
#[derive(Clone)]
pub enum ConfigSource {
    // The configuration that the application gave.
    Application(Arc<ClientConfig>),
    // The function that builds the configuration of a connection.
    #[cfg(feature = "tls")]
    Builder(fn() -> Result<Arc<ClientConfig>, rustls::Error>),
}

impl ConfigSource {
    // Returns the configuration, building it first if the application gave none. Building can read
    // the certificates of the operating system from files, so it runs on a blocking thread.
    pub async fn load(self) -> Result<Arc<ClientConfig>, Box<dyn Error + Send + Sync>> {
        match self {
            Self::Application(config) => Ok(config),
            #[cfg(feature = "tls")]
            Self::Builder(build) => {
                let built = task::spawn_blocking(build)
                    .await
                    // The error of the task can carry the message of a panic, so it is not kept.
                    .map_err(|_| "the TLS configuration was not built")?;

                Ok(built?)
            },
        }
    }
}

// Leaves the configuration out of the `Debug` output of `Connector`, because it can hold a client
// certificate, and the address of a function, which changes from run to run.
impl fmt::Debug for ConfigSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfigSource").finish_non_exhaustive()
    }
}
