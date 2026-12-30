//! Hands a supervised child to the NDJSON driver.

use std::io;

use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
};

use super::settings::Settings;
use crate::{Connection, ConnectionBuilder, connection::Session, ipc::Child};

impl Connection {
    /// Starts a JSON-RPC connection over the child's stdout and stdin.
    ///
    /// Take any remaining piped stderr with [`Self::take_stderr`] before exchanging messages.
    /// Read it alongside the connection so that the child can continue writing.
    /// [`Self::wait_child`] observes the exit status without stopping the connection.
    ///
    /// # Errors
    ///
    /// Returns an I/O error outside a Tokio runtime. Dropping the child starts cleanup.
    pub fn from_child(child: Child) -> io::Result<Self> {
        Self::builder().build_from_child(child)
    }
}

impl ConnectionBuilder {
    /// Starts an NDJSON connection to a child with this builder's line and queue settings.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Connection::from_child`].
    pub fn build_from_child(self, mut child: Child) -> io::Result<Connection> {
        let runtime = Handle::try_current().map_err(io::Error::other)?;
        let settings = Settings::from(self);
        let stderr = child.take_stderr();
        let (release, released) = mpsc::channel(1);
        let (status, receiver) = watch::channel(None);
        let mut session = Session::start(&runtime, settings.limits, move |driver| async move {
            driver
                .child(
                    child,
                    settings.allow_missing_jsonrpc,
                    settings.inspect_lines,
                    released,
                    status,
                )
                .await
                .map(Some)
        });
        session.child_status = Some(receiver);
        if let Some(pipe) = stderr {
            session.hold_stderr(pipe, release);
        }

        Ok(session.into_connection())
    }
}
