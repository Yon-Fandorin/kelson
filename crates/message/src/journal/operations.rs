//! Lists and removes subscriptions on the attached journal.

use super::{Access, Subscription, SubscriptionInfo};
use crate::{Error, Kind, Result, dispatch::Dispatch};

impl Dispatch {
    pub async fn journal(&self) -> Result<Access<'_>> {
        let started = self.start().await?;
        let store = self.journal.as_ref().ok_or_else(|| {
            Error::from_kind(Kind::FailedPrecondition)
                .context("attach a journal before this operation")
        })?;

        Ok(store.access(started))
    }

    pub async fn subscriptions(&self) -> Result<Vec<SubscriptionInfo>> {
        self.journal()
            .await?
            .subscriptions()
            .await
            .map(|rows| rows.into_iter().map(|(info, _)| info).collect())
    }

    pub async fn remove_subscription(&self, subscription: &Subscription) -> Result<usize> {
        let store = self.journal().await?;
        let active = self
            .routes
            .iter()
            .find(|r| Subscription::from(r.registration()) == *subscription)
            .map(|r| r.slots.kind);

        store.remove(subscription, active).await
    }
}
