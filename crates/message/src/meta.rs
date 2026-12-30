use std::time::SystemTime;

use iri_string::{percent_encode::PercentEncoded, spec::UriSpec};
use uuid::Uuid;

/// Identifier of a submitted command, as in `let id: CommandId = app.send(job).await?;`.
pub type CommandId = Uuid;

/// Routing and lineage for a local invocation.
/// Read `cx.meta().attempt` to distinguish a retry.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Meta {
    /// UUID v7 of this message, or the nil UUID for an application context.
    pub id: Uuid,

    /// Origin of the message.
    pub source: String,

    /// Registered topic or method. An application context has no topic.
    pub topic: &'static str,

    /// Schema version, starting at one.
    pub version: u32,

    /// Ordering key within a consumer group.
    pub key: Option<String>,

    /// Sequence number assigned by the store on commit.
    pub seq: Option<u64>,

    /// Wall time when the sender created this message.
    pub time: SystemTime,

    /// Identifier shared by the whole call chain.
    pub correlation_id: Uuid,

    /// Message that triggered this one, if any.
    pub causation_id: Option<Uuid>,

    /// One-based attempt number. Only a retry after a recorded failure advances it.
    pub attempt: u32,
}

impl Meta {
    /// Returns the CloudEvents schema identifier `urn:kelson:{topic}:{version}`.
    /// For example, `meta.dataschema()` encodes only the topic in `urn:kelson:report%2Fbuild:1`.
    pub fn dataschema(&self) -> String {
        let topic = PercentEncoded::<_, UriSpec>::unreserve(self.topic);

        format!("urn:kelson:{topic}:{}", self.version)
    }
}
