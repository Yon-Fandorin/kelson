//! Queue control by command ID.

use super::state::Dispatch;
use crate::{CancelDecision, CommandId, Error, Kind, Result, Status, store::Store};

impl Dispatch {
    pub async fn status(&self, id: CommandId) -> Result<Option<Status>> {
        let _started = self.start().await?;
        let status = self.memory.status(id);
        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        if status.is_none()
            && let Some(store) = &self.journal
        {
            return store.access(_started).status(id).await;
        }

        Ok(status)
    }

    pub async fn cancel(&self, id: CommandId) -> Result<CancelDecision> {
        let started = self.start().await?;
        if let Some(answer) = self
            .driver
            .memory
            .cancel(id, started, self.memory.cancel(id))
            .await?
        {
            return Ok(answer);
        }

        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        if let Some(store) = &self.journal {
            let notify = self.driver.journal.cancellation(id, started).await?;
            if let Some(answer) = store.access(started).cancel(id, notify).await? {
                return Ok(answer);
            }
        }

        Err(Error::from_kind(Kind::NotFound).context(format!(
            "unknown command {id}, check the ID and retention period"
        )))
    }

    pub async fn release_dead(&self, group: &str, id: CommandId) -> Result<()> {
        let _started = self.start().await?;
        let result = self.memory.release_dead(group, id);
        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        if let Err(error) = &result
            && error.kind() == Kind::NotFound
            && let Some(store) = &self.journal
        {
            return store.access(_started).release_dead(group, id).await;
        }

        result
    }
}
