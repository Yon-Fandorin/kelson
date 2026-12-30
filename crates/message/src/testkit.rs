//! A stub for testing code that sends messages.
//!
//! Enable the `testkit` feature on your `kelson-message` dev-dependency. Register a stub
//! and call [`Dispatcher::drain`](crate::Dispatcher::drain) to run the available work.
//! This example also uses `serde` with `derive` and `tokio` with `macros`, `rt` and `time`.
//!
//! ```rust,test_harness
//! use kelson_message::{Command, Dispatcher, Result, Status, testkit::handler_fn};
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Command, Serialize, Deserialize)]
//! #[command(topic = "report.build")]
//! struct BuildReport {
//!     month: u8,
//! }
//!
//! #[tokio::test]
//! async fn delivers_a_report() -> Result<()> {
//!     let mut app = Dispatcher::new("reports");
//!     app.handle::<BuildReport>(handler_fn(|_, report: BuildReport| {
//!         assert_eq!(report.month, 5);
//!
//!         Ok(())
//!     }))?;
//!
//!     app.send(BuildReport { month: 5 }).await?;
//!     let deliveries = app.drain().await?;
//!     assert_eq!(deliveries[0].status, Status::Succeeded);
//!
//!     Ok(())
//! }
//! ```
//!
//! With an in-memory dispatcher, first register a handler for each command your
//! code sends. To test a handler directly, import [`Handler`], create a context with
//! `let mut cx = app.cx();`, call `handler.handle(&mut cx, msg).await?` and inspect
//! `cx.outbox()` before commit.

use crate::{Cx, Handler, Message, Result};

/// Adapts a synchronous closure to a [`Handler`] for tests that need a stub.
/// To read a field, name the message type, as in `handler_fn(|_, job: BuildReport| ..)`.
pub fn handler_fn<M: Message>(
    handle: impl Fn(&mut Cx, M) -> Result<M::Reply> + Send + Sync + 'static,
) -> impl Handler<M> {
    Stub(handle)
}

struct Stub<F>(F);

impl<M: Message, F> Handler<M> for Stub<F>
where
    F: Fn(&mut Cx, M) -> Result<M::Reply> + Send + Sync + 'static,
{
    async fn handle(&self, cx: &mut Cx, msg: M) -> Result<M::Reply> {
        (self.0)(cx, msg)
    }
}
