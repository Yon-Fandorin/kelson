use std::time::SystemTime;

use crate::store::Registration;

/// A subscriber identified by group, topic and version.
/// For example, `Subscription::new("mail", "report.built", 1)` selects one route.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub struct Subscription {
    /// Stable consumer group.
    pub group: String,

    /// Registered topic.
    pub topic: String,

    /// Message schema version.
    pub version: u32,
}

impl Subscription {
    /// Selects a stored route with `Subscription::new(group, topic, version)`.
    pub fn new(group: impl Into<String>, topic: impl Into<String>, version: u32) -> Self {
        Self {
            group: group.into(),
            topic: topic.into(),
            version,
        }
    }
}

impl From<Registration> for Subscription {
    fn from(route: Registration) -> Self {
        Self::new(route.group, route.topic, route.version)
    }
}

/// Backlog and registration time for a route returned by `app.subscriptions().await?`.
#[derive(Debug)]
#[non_exhaustive]
pub struct SubscriptionInfo {
    /// Persistent identity of this subscriber.
    pub subscription: Subscription,

    /// Count of unfinished deliveries, including blocked keys.
    pub pending: u64,

    /// Append time of the oldest unfinished message.
    pub oldest: Option<SystemTime>,

    /// Last time the application registered this route.
    pub seen: SystemTime,
}
