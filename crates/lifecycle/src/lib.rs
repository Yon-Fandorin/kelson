#![cfg_attr(docsrs, feature(doc_cfg))]

//! Keep one [`Lifecycle`] in the service and share its [`Handle`] with request handlers.
//! Each handler holds a [`Permit`] until it finishes, including any cleanup.
//! Use [`Handle::limited`] to create a [`ConcurrencyLimit`] and share it across handlers.
//! Each [`LimitedPermit`] counts toward the same drain.
//!
//! This worker starts cleanup when [`Handle::closed`] resolves. The sleep
//! simulates work that can safely stop when [`Handle::stopped`] resolves.
//! Run the example with Tokio's `macros`, `rt`, and `time` features.
//!
//! ```
//! use std::time::Duration;
//!
//! use kelson_lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock};
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut service = Lifecycle::new();
//!     let handle = service.handle();
//!     service.mark_ready();
//!
//!     let permit = handle.try_admit().ok_or("service unavailable")?;
//!     let worker = permit.spawn(async move {
//!         handle.closed().await;
//!         let cleanup = tokio::time::sleep(Duration::from_millis(10));
//!         tokio::select! {
//!             () = cleanup => true,
//!             () = handle.stopped() => false,
//!         }
//!     });
//!
//!     let outcome = service.shutdown(&SystemClock, Shutdown::default()).await;
//!     let cleaned_up = worker.await?;
//!     assert_eq!(outcome?, DrainOutcome::Drained);
//!     assert!(cleaned_up);
//!
//!     Ok(())
//! }
//! ```
//!
//! The application decides when to call [`Lifecycle::shutdown`]. To wait for SIGINT,
//! SIGTERM, Ctrl+C or Ctrl+Break, enable the `signal` feature and use `Signals`.
//! To stop immediately on a second signal, drop the shutdown future. This closes
//! admission and requests cancellation. The application decides how to clean up or
//! abort unresponsive tasks.
//!
//! To close admission before waiting, keep the [`Drain`] returned by
//! [`Lifecycle::quiesce`]. You can update external health checks between
//! these steps or apply your own deadline to [`Drain::wait`].
//!
//! ```
//! use kelson_lifecycle::{Lifecycle, Phase};
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut service = Lifecycle::new();
//!     let handle = service.handle();
//!     service.mark_ready();
//!     let permit = handle.try_admit().ok_or("service unavailable")?;
//!
//!     let drain = service.quiesce();
//!     assert!(handle.try_admit().is_none());
//!     drop(permit);
//!
//!     drain.wait().await;
//!     assert_eq!(handle.phase(), Phase::Draining);
//!     drop(drain);
//!     assert_eq!(handle.phase(), Phase::Stopped);
//!
//!     Ok(())
//! }
//! ```

// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod budget;
mod concurrency_limit;
mod error;
mod handle;
mod isolated;
mod lifecycle;
mod limited_permit;
mod permit;
mod shutdown;
#[cfg(feature = "signal")]
mod signals;
mod state;

pub use kelson_time::{Clock, SystemClock, TimeOverflow};
pub use tokio;

#[cfg(feature = "signal")]
pub use self::signals::Signals;
pub use self::{
    concurrency_limit::ConcurrencyLimit,
    error::AdmitError,
    handle::Handle,
    lifecycle::{Drain, DrainOutcome, Lifecycle},
    limited_permit::LimitedPermit,
    permit::Permit,
    shutdown::Shutdown,
    state::Phase,
};
