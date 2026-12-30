#![cfg_attr(docsrs, feature(doc_cfg))]

//! Use the same clock to set a deadline and wait for it.
//!
//! In `src/main.rs`, use [`SystemClock`] with Tokio's `macros`, `rt`, and `time`
//! features. A custom runtime must enable its time driver.
//!
//! ```
//! use std::time::Duration;
//!
//! use kelson_time::{Clock, SystemClock};
//!
//! fn wait_for_retry(clock: &impl Clock) -> impl Future<Output = ()> {
//!     clock.sleep(Duration::from_millis(10))
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() {
//!     wait_for_retry(&SystemClock).await;
//! }
//! ```
//!
//! `wait_for_retry` sets the deadline when you call it, even if you poll the future later.
//! A delay too long to add to the current instant never ends. To validate a delay, reject
//! `None` from `clock.now().checked_add(delay)` and pass the deadline to [`Clock::sleep_until`].
//!
//! To swap the clock of a service without a type parameter, store an `Arc<dyn Clock>`. It
//! implements [`Clock`] itself.
//!
//! ```
//! use std::{sync::Arc, time::Duration};
//!
//! use kelson_time::{Clock, SystemClock};
//!
//! #[derive(Clone, Debug)]
//! struct Billing {
//!     clock: Arc<dyn Clock>,
//! }
//!
//! impl Billing {
//!     async fn settle_later(&self) {
//!         self.clock.sleep(Duration::from_millis(10)).await;
//!     }
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() {
//!     let billing = Billing {
//!         clock: Arc::new(SystemClock),
//!     };
//!     billing.settle_later().await;
//! }
//! ```
//!
//! ## Features
//!
//! No features are enabled by default.
//!
//! | Feature | What it adds |
//! | --- | --- |
//! | `testkit` | `testkit::FakeClock` lets tests advance both clocks or set wall time alone. |

// Run the package README examples with the feature they use.
#![cfg_attr(all(doctest, feature = "testkit"), doc = include_str!("../README.md"))]

mod clock;
mod error;
mod system;
#[cfg(feature = "testkit")]
pub mod testkit;

pub use self::{clock::Clock, error::TimeOverflow, system::SystemClock};
