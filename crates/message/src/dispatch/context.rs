//! What a handler or an application-owned unit of work can do.

use std::{
    fmt,
    num::NonZeroU64,
    time::{Duration, Instant, SystemTime},
};

#[cfg(feature = "postgres")]
use sqlx::{PgConnection, Postgres, Transaction};

use super::{dispatcher::Dispatcher, options::SendOptions, scope::Scope, stream::Stream};
use crate::{CancelDecision, Command, CommandId, Envelope, Event, Meta, Request, Result};

/// Context of a handler invocation or application-owned unit of work.
/// Use `let mut cx = app.cx();` to stage messages outside a handler.
pub struct Cx {
    dispatcher: Dispatcher,
    scope: Scope,
}

impl Scope {
    pub fn into_cx(self) -> Cx {
        Cx {
            dispatcher: self.app.clone().into_dispatcher(),
            scope: self,
        }
    }
}

impl From<Cx> for Scope {
    fn from(cx: Cx) -> Self {
        cx.scope
    }
}

impl Cx {
    /// Returns the headers of the incoming message, as in `let id = cx.meta().id;`.
    pub fn meta(&self) -> &Meta {
        &self.scope.meta
    }

    /// Returns the monotonic limit of this attempt or call, if any.
    /// Check `cx.deadline().is_some()` before choosing a shorter timeout.
    pub fn deadline(&self) -> Option<Instant> {
        self.scope.deadline
    }

    /// Returns the exclusive wall deadline shared across attempts.
    /// Compare `cx.expires_at()` with the dispatcher's wall clock.
    pub fn expires_at(&self) -> Option<SystemTime> {
        self.scope.expires_at
    }

    /// Returns the dispatcher for independent work such as `cx.dispatcher().send(job).await?`.
    /// Independent sends are rejected once admission closes, even inside a running handler.
    pub fn dispatcher(&self) -> &Dispatcher {
        &self.dispatcher
    }

    /// Waits until this work is cancelled or the service stops. Use `cx.cancelled().await`
    /// in a select branch. A journal handler can then await cleanup. After command
    /// cancellation the memory queue drops the handler the next time it yields.
    pub async fn cancelled(&self) {
        self.scope.cancelled().await;
    }

    /// Defers a queued job without spending an attempt, as in `cx.snooze(Duration::from_secs(5))?`.
    /// Snoozing discards all messages staged during this attempt.
    ///
    /// # Errors
    ///
    /// Returns an error outside a delivery or for a zero or excessive delay.
    pub fn snooze(&mut self, delay: Duration) -> Result<()> {
        self.scope.snooze(delay)
    }

    /// Stages a command with `let id = cx.send(job)?;`.
    /// A non-durable command enters memory only after success.
    ///
    /// # Errors
    ///
    /// Returns an error if encoding fails or a required local handler is missing.
    /// PostgreSQL resolves durable commands without a local handler at commit.
    pub fn send<C: Command>(&mut self, command: C) -> Result<CommandId> {
        self.send_with(command, SendOptions::new())
    }

    /// Stages a command with a schedule and lifetime using `cx.send_with(job, options)?`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send`] and rejects schedules or expiry times outside
    /// the limits in [`SendOptions`].
    pub fn send_with<C: Command>(&mut self, command: C, options: SendOptions) -> Result<CommandId> {
        self.scope.send_with(command, options)
    }

    /// Stages a command for a wall time with `cx.send_at(job, midnight)?`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send_with`].
    pub fn send_at<C: Command>(&mut self, command: C, at: SystemTime) -> Result<CommandId> {
        self.send_with(command, SendOptions::new().at(at))
    }

    /// Stages a delayed command with `cx.send_after(job, delay)?`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send_with`].
    pub fn send_after<C: Command>(&mut self, command: C, delay: Duration) -> Result<CommandId> {
        self.send_with(command, SendOptions::new().after(delay))
    }

    /// Stages a whole batch with `let ids = cx.send_all([a, b])?;`.
    /// The 8 MiB journal limit applies to the entire outbox at commit.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send`] without staging a partial batch.
    pub fn send_all<C: Command>(
        &mut self,
        commands: impl IntoIterator<Item = C>,
    ) -> Result<Vec<CommandId>> {
        self.scope.send_all(commands)
    }

    /// Stages an event with `cx.publish(event)?`.
    /// Non-durable events enter memory immediately and survive handler failure.
    ///
    /// # Errors
    ///
    /// Returns an error if encoding or immediate admission fails.
    pub fn publish<E: Event>(&mut self, event: E) -> Result<()> {
        self.scope.publish(event)
    }

    /// Returns messages in staging order. With a journal, volatile commands come last.
    /// Each envelope owns a copy of the headers and shares the encoded body.
    /// Use `cx.outbox().count()` to inspect the batch.
    pub fn outbox(&self) -> impl Iterator<Item = Envelope> {
        self.scope.outbox()
    }

    /// Submits an application outbox with `cx.commit().await?`.
    /// The journal portion shares one transaction and is limited to 8 MiB including
    /// bodies, sources, topics and keys. Volatile commands enter memory after it commits.
    ///
    /// # Errors
    ///
    /// Returns an error for a handler context, closed admission or a store failure.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn commit(self) -> Result<()> {
        self.scope.commit(None).await
    }

    /// Submits one journal command below a backlog limit with `cx.commit_if_below(max).await?`.
    ///
    /// # Errors
    ///
    /// Returns an error for memory commands, an invalid batch, a full queue or a failed commit.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn commit_if_below(self, max: NonZeroU64) -> Result<()> {
        self.scope.commit(Some(max)).await
    }

    /// Borrows the PostgreSQL connection for this delivery, opening a transaction on first use.
    ///
    /// A command or event handler can call `cx.tx().await?` repeatedly. Each call
    /// borrows the same `READ COMMITTED` transaction from the application pool.
    /// Do not send `COMMIT` or `ROLLBACK`. Only the worker can commit the delivery
    /// with your changes. After `SET LOCAL ROLE`, run `RESET ROLE` before returning.
    /// Propagate SQL errors with `?` or handle conflicts with `ON CONFLICT` or a savepoint.
    ///
    /// ```no_run
    /// use kelson_message::{Cx, Event, Result, sqlx};
    ///
    /// #[derive(Event, serde::Serialize, serde::Deserialize)]
    /// #[event(topic = "order.shipped")]
    /// struct Shipped(i64);
    ///
    /// async fn ship(cx: &mut Cx, id: i64) -> Result<()> {
    ///     sqlx::query("UPDATE orders SET shipped = true WHERE id = $1 RETURNING id")
    ///         .bind(id).fetch_one(cx.tx().await?).await?;
    ///     cx.publish(Shipped(id))
    /// }
    /// ```
    ///
    /// The handler can run more than once. Only the attempt holding the lease can
    /// commit these writes with its durable messages and successful completion.
    /// Failure, cancellation, snoozing and expiry roll the writes back. A cancellation
    /// request still allows an on-time success. External effects, [`Self::call`] and
    /// sends through [`Self::dispatcher`] are independent.
    ///
    /// To prevent automatic retries after a failure or the first expired lease,
    /// set `max_retries(0)` and `max_interruptions(std::num::NonZeroU32::new(1))`
    /// on the [delivery policy](crate::DeliveryPolicy) before registering the handler.
    ///
    /// # Errors
    ///
    /// Returns `FailedPrecondition` outside a PostgreSQL delivery, or a database error
    /// if the transaction cannot start.
    #[cfg(feature = "postgres")]
    pub async fn tx(&mut self) -> Result<&mut PgConnection> {
        self.scope.tx().await
    }

    /// Writes all durable messages staged with [`Dispatcher::cx`] in one savepoint.
    /// Call `cx.write_in(&mut tx).await?` just before committing. Key locks last until
    /// the outer transaction ends. Non-durable events already entered memory on publication.
    ///
    /// Use `READ COMMITTED` on the journal's database. First use registers subscriptions
    /// independently, so prepare a worker before taking the last pool connection.
    /// Roll back the whole transaction on error or cancellation. On a deadlock, retry
    /// the whole transaction. The caller owns the commit, so admission skips history
    /// and workers discover new deliveries by polling.
    ///
    /// # Errors
    ///
    /// Returns `FailedPrecondition` for a handler context, a volatile command, a missing
    /// PostgreSQL journal, a different journal or another isolation level. Encoding limits,
    /// closed admission and database failures also reject the batch.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(feature = "postgres")]
    pub async fn write_in(self, tx: &mut Transaction<'_, Postgres>) -> Result<()> {
        self.scope.write_in(tx).await
    }

    /// Calls a handler with `let report = cx.call(GetReport).await?;`.
    /// A successful call commits its own outputs even if the caller later fails.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Dispatcher::call`] and respects the caller's deadline and
    /// cancellation. If the journal cannot start writing the request's output within five
    /// seconds, this returns `Unavailable`.
    ///
    /// # Panics
    ///
    /// Polling a timeout requires a Tokio runtime with time enabled.
    pub async fn call<R: Request>(&mut self, request: R) -> Result<R::Reply> {
        self.scope.request(request, Stream::Handler).await
    }

    /// Delivers items immediately, as in `cx.call_stream(req, |item| consume(item)).await?`.
    /// The receiver may observe items even when the call later fails.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::call`], including any error the handler propagates from
    /// [`Self::emit`].
    ///
    /// # Panics
    ///
    /// Polling a timeout requires a Tokio runtime with time enabled.
    pub async fn call_stream<R: Request>(
        &mut self,
        request: R,
        receive: impl Fn(R::Stream) + Send + Sync + 'static,
    ) -> Result<R::Reply> {
        self.scope.request(request, Stream::receiver(receive)).await
    }

    /// Emits one item with `cx.emit(part)?` or records it in an application context.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing receiver or an incompatible item type.
    pub fn emit<T: Send + Sync + 'static>(&mut self, item: T) -> Result<()> {
        self.scope.stream.emit(item)
    }

    /// Reads locally emitted items in order, for example `cx.emitted::<Part>().count()`.
    pub fn emitted<T: 'static>(&self) -> impl Iterator<Item = &T> {
        self.scope.stream.emitted()
    }

    /// Requests cancellation immediately, for example `let decision = cx.cancel(id).await?;`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Dispatcher::cancel`].
    ///
    /// # Panics
    ///
    /// Polling a timeout requires a Tokio runtime with time enabled.
    pub async fn cancel(&self, id: CommandId) -> Result<CancelDecision> {
        self.scope.check_start()?;

        self.dispatcher.cancel(id).await
    }
}

impl fmt::Debug for Cx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cx")
            .field("meta", &self.scope.meta)
            .finish_non_exhaustive()
    }
}
