use crate::{Cx, Message, Result};

/// A service that handles one message per invocation.
/// Register it with `app.handle::<BuildReport>(Reports)?`.
pub trait Handler<M: Message>: Send + Sync + 'static {
    /// Handles one delivery and returns its reply.
    ///
    /// # Errors
    ///
    /// An error discards staged messages. For queued work, its retry classification
    /// determines whether the handler may run again.
    fn handle(&self, cx: &mut Cx, msg: M) -> impl Future<Output = Result<M::Reply>> + Send;
}
