//! Configures the free space required for new journal submissions.

use std::{path::Path, sync::Arc, time::SystemTime};

use super::store::{SqliteStore, connect};
use crate::Result;

/// Disk headroom for new journal submissions.
/// Use `SqliteOptions::default().min_free_bytes(bytes).open(dir).await?`.
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct SqliteOptions {
    minimum: Option<u64>,
}

impl SqliteOptions {
    /// Pauses new submissions below the given free bytes and resumes at twice that value.
    /// For example, `options.min_free_bytes(1 << 30)` sets a one GiB threshold.
    /// The writer samples free space in the data directory once a second. A failed
    /// measurement leaves the previous decision in effect. Existing submission keys,
    /// results and follow-up messages still work while new submissions are paused.
    pub fn min_free_bytes(mut self, bytes: u64) -> Self {
        self.minimum = Some(bytes);

        self
    }

    /// Opens a journal with `options.open(dir).await?`.
    /// By default the threshold is the smaller of one GiB and five percent of the volume.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`SqliteStore::open`].
    pub async fn open(self, path: impl AsRef<Path>) -> Result<SqliteStore> {
        connect(path.as_ref(), true, Arc::new(SystemTime::now), self.minimum).await
    }
}
