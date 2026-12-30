#![cfg_attr(docsrs, feature(doc_cfg))]

//! Queue typed commands and events or call a request handler directly.
//!
//! Use a Tokio runtime with time enabled. When building a runtime by hand, call
//! `Builder::enable_time()`. The example runs in memory. To keep work across restarts,
//! enable `sqlite` or `postgres` and attach a journal before the first send with
//! `app.journal(SqliteStore::open("state/jobs").await?)?;` or
//! `app.journal(PgStore::open(pool).await?)?;`.
//!
//! # Running a service
//!
//! Until `mark_ready()`, sends are rejected and the worker waits. Here the first
//! report triggers shutdown. A server can wait for its shutdown signal instead.
//!
//! ```standalone_crate
//! use std::sync::Arc;
//!
//! use kelson_message::{Command, Cx, Dispatcher, Error, Handler, Result, Status, lifecycle::Lifecycle};
//! use serde::{Deserialize, Serialize};
//! use tokio::sync::Notify;
//!
//! #[derive(Command, Serialize, Deserialize)]
//! #[command(topic = "report.build", key = month, retry(max = 3))]
//! struct BuildReport {
//!     month: u8,
//! }
//!
//! struct Reports(Arc<Notify>);
//!
//! impl Handler<BuildReport> for Reports {
//!     async fn handle(&self, _cx: &mut Cx, job: BuildReport) -> Result<()> {
//!         assert_eq!(job.month, 5);
//!         self.0.notify_one();
//!         Ok(())
//!     }
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<()> {
//!     let finished = Arc::new(Notify::new());
//!     let mut service = Lifecycle::new();
//!     let mut app = Dispatcher::new("jobs");
//!     app.lifecycle(service.handle())?;
//!     app.handle::<BuildReport>(Reports(finished.clone()))?;
//!     service.mark_ready();
//!
//!     let id = app.send(BuildReport { month: 5 }).await?;
//!     let worker = app.worker().await?;
//!     let shutdown = async {
//!         finished.notified().await;
//!         service.quiesce().wait().await;
//!         Ok::<_, Error>(())
//!     };
//!     tokio::try_join!(worker.run(), shutdown)?;
//!     assert_eq!(app.status(id).await?, Some(Status::Succeeded));
//!     Ok(())
//! }
//! ```
//!
//! In tests, call `let log = app.record_history()?;` before sending. Use
//! `let attempts = app.drain().await?;` to run available jobs in both queues and
//! inspect `log.entries()` and `log.deliveries()` without waiting for future schedules.
//!
//! # Admission
//!
//! The first use registers durable subscriptions independently of the first submission.
//! They can persist even when the caller drops the send. Registration, admission and
//! operator requests normally have a five-second wait limit per operation. PostgreSQL
//! allows 30 seconds for replay and subscription removal, with five seconds per lock.
//! If the writer cannot start in time, it returns `Unavailable`. An accepted write waits
//! for confirmation. A request's own deadline and cancellation apply until writing starts.
//!
//! Only durable routes create journal subscriptions. Changing a route to
//! `durable = false` leaves its stored subscription and pending deliveries intact.
//! The handler can still finish those deliveries. New messages use memory.
//!
//! # Delivery guarantees
//!
//! Journal delivery is **at least once**. A restart can repeat an external effect, so
//! use a stable business key at the destination. A successful journal delivery and its
//! durable follow-ups share one journal commit. Memory and external services are outside
//! that transaction. A successful nested request commits independently of its caller.
//!
//! Keys order work across topics within one consumer group and one queue. Each group,
//! topic and version has ten handler slots by default, shared between the queues.
//! Set a worker limit when many handlers share a scarce resource.
//!
//! A command marked `durable = false` enters memory after the handler succeeds.
//! A non-durable event enters memory immediately and survives a later handler failure.
//!
//! Request shutdown through [`Dispatcher::lifecycle`] and wait for the worker to finish
//! running handlers. The worker stops taking new jobs when admission closes. Unstarted
//! memory work disappears on exit, including follow-up commands. Use the journal for
//! jobs that must survive shutdown. Without a lifecycle, [`Worker::run`] runs indefinitely.

#![cfg_attr(doctest, doc = include_str!("../README.md"))]

#[cfg(test)]
extern crate self as kelson_message;

mod cancel_decision;
mod delivery;
mod discard;
mod dispatch;
mod envelope;
mod handler;
mod history;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
mod journal;
mod memory;
mod message;
mod meta;
mod policy;
#[cfg(feature = "postgres")]
mod postgres;
mod rejection;
#[cfg(feature = "sqlite")]
mod sqlite;
mod store;
mod submitted;
#[cfg(feature = "testkit")]
pub mod testkit;
mod worker;

pub use kelson_error::{Error, ErrorRecord, Kind, Result, Retry};
pub use kelson_lifecycle as lifecycle;
pub use kelson_macros::{Command, Event, Request};
pub use kelson_time::{Clock, SystemClock};
pub use serde;
#[cfg(feature = "postgres")]
pub use sqlx;
pub use uuid;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub use self::journal::{
    Job, JobQuery, Journal, Replay, Retention, Subscription, SubscriptionInfo,
};
#[cfg(feature = "postgres")]
pub use self::postgres::PgStore;
#[cfg(feature = "sqlite")]
pub use self::sqlite::{SqliteOptions, SqliteStore};
pub use self::{
    cancel_decision::CancelDecision,
    delivery::{Delivery, Queue, Status},
    dispatch::{Cx, DEFAULT_APPLICATION_GROUP, Dispatcher, SendOptions, Submission},
    envelope::{Envelope, MAX_PAYLOAD},
    handler::Handler,
    history::History,
    message::{Command, Event, Message, MessageKind, Request},
    meta::{CommandId, Meta},
    policy::{DeliveryPolicy, OnExhausted, Ordering},
    rejection::{Rejection, rejection},
    submitted::Submitted,
    worker::Worker,
};

#[cfg(test)]
mod tests;
