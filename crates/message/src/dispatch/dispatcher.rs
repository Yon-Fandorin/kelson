//! The application's handle to registration, sending, and queue control.

use std::{
    fmt,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

#[cfg(feature = "postgres")]
use sqlx::{Postgres, Transaction};

use super::{
    context::Cx, options::SendOptions, registration::configure, route::Routes, scope::Scope,
    state::Dispatch, submission::Submission,
};
use crate::{
    CancelDecision, Clock, Command, CommandId, Delivery, DeliveryPolicy, Event, Handler, History,
    Message, Request, Result, Status, Submitted, SystemClock, Worker, lifecycle,
    worker::{Settings, drive},
};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use crate::{Job, JobQuery, Journal, Replay, Subscription, SubscriptionInfo};

/// A router that matches calls and queued messages to registered handlers.
/// Finish configuring `Dispatcher::new("jobs")` before cloning it or starting work.
#[derive(Clone)]
pub struct Dispatcher {
    app: Arc<Dispatch>,
}

impl Dispatch {
    pub fn into_dispatcher(self: Arc<Self>) -> Dispatcher {
        Dispatcher { app: self }
    }

    #[cfg(all(test, feature = "postgres"))]
    pub fn of(app: &Dispatcher) -> &Arc<Self> {
        &app.app
    }
}

impl Dispatcher {
    /// Creates an in-memory dispatcher, for example `Dispatcher::new("jobs")`.
    pub fn new(name: impl Into<String>) -> Self {
        Self::with_clock(name, SystemClock)
    }

    /// Creates a dispatcher with a shared time source, as in `Dispatcher::with_clock("jobs",
    /// clock)`. PostgreSQL uses database time to evaluate schedules and deadlines.
    /// Keep the dispatcher clock synchronized with the server.
    pub fn with_clock(name: impl Into<String>, clock: impl Clock + 'static) -> Self {
        let source = format!("kelson://{}/local", name.into());

        Dispatch::new(&source, Arc::new(clock), Routes::default()).into_dispatcher()
    }

    /// Reads the clock used by the queues, as in `let now = app.wall_time();`.
    pub fn wall_time(&self) -> SystemTime {
        self.app.clock.wall_time()
    }

    /// Waits on the dispatcher clock, for example `app.sleep_until(deadline).await;`.
    ///
    /// # Panics
    ///
    /// With the system clock, waiting for a future deadline requires a Tokio time driver.
    pub async fn sleep_until(&self, deadline: Instant) {
        self.app.clock.sleep_until(deadline).await;
    }

    /// Connects worker shutdown and admission to `app.lifecycle(service.handle())?`.
    /// Register handlers and call `service.mark_ready()` before sending work.
    ///
    /// # Errors
    ///
    /// Returns an error after configuration or if a lifecycle is already attached.
    pub fn lifecycle(&mut self, handle: lifecycle::Handle) -> Result<()> {
        configure(&mut self.app)?.attach_lifecycle(handle)
    }

    /// Attaches the default queue for durable messages with
    /// `app.journal(SqliteStore::open(dir).await?)?` or `app.journal(PgStore::open(pool).await?)?`.
    /// With PostgreSQL, a sender can omit durable command handlers. Start a worker
    /// before sending so the journal knows which group handles each command.
    /// PostgreSQL checks schedules and deadlines against the database clock.
    /// Unlike SQLite, PostgreSQL rejects NUL in app names and submission key scopes.
    ///
    /// # Errors
    ///
    /// Returns an error after configuration, for a second journal or for a SQLite store
    /// already attached to another dispatcher.
    /// Clone the same dispatcher to share its journal.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub fn journal(&mut self, store: impl Into<Journal>) -> Result<()> {
        configure(&mut self.app)?.attach_journal(store.into())
    }

    /// Enables an unbounded test log with `let log = app.record_history()?;`.
    ///
    /// # Errors
    ///
    /// Returns an error once the dispatcher is shared or active.
    pub fn record_history(&mut self) -> Result<History> {
        Ok(configure(&mut self.app)?.record_history())
    }

    /// Sets the group used by `handle`, for example `app.set_application_group("reports")?`.
    /// Renaming a group leaves its journal deliveries in the original group.
    ///
    /// # Errors
    ///
    /// Returns an error for a blank name or after registration or configuration.
    pub fn set_application_group(&mut self, group: impl Into<String>) -> Result<()> {
        configure(&mut self.app)?.set_group(group.into())
    }

    /// Sets one policy across groups, as in `app.set_policy::<BuildReport>(policy)?`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid [`DeliveryPolicy`], a request, a registered type or late
    /// configuration.
    pub fn set_policy<M: Message>(&mut self, policy: DeliveryPolicy) -> Result<()> {
        configure(&mut self.app)?.set_policy::<M>(policy)
    }

    /// Registers an application handler, as in `app.handle::<BuildReport>(Reports)?`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid metadata, conflicting routes or late configuration.
    pub fn handle<M: Message>(&mut self, handler: impl Handler<M>) -> Result<()> {
        configure(&mut self.app)?.handle::<M>(handler)
    }

    /// Adds a named event subscriber with `app.subscribe::<ReportBuilt>("mail", Mailer)?`.
    /// A new journal subscription receives events published after registration.
    ///
    /// # Errors
    ///
    /// Returns an error for a blank group, invalid metadata, a conflicting route or late
    /// configuration.
    pub fn subscribe<E: Event>(
        &mut self,
        group: impl Into<String>,
        handler: impl Handler<E>,
    ) -> Result<()> {
        configure(&mut self.app)?.subscribe::<E>(&group.into(), handler)
    }

    /// Opens an application context for staging work with `let mut cx = app.cx();`.
    /// Drop it to discard staged messages or call [`Cx::commit`] to submit them.
    pub fn cx(&self) -> Cx {
        Scope::application(self.app.clone()).into_cx()
    }

    /// Queues a command and returns its ID, as in `let id = app.send(job).await?;`.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` for a missing local handler. Durable PostgreSQL commands
    /// instead require one matching registered group and return `FailedPrecondition`
    /// if the journal cannot identify one. Invalid bodies and rejected submissions also fail.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn send<C: Command>(&self, command: C) -> Result<CommandId> {
        self.send_with(command, SendOptions::new()).await
    }

    /// Submits a scheduled command with `app.send_with(job, options).await?`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send`] and rejects schedules or expiry times outside
    /// the limits in [`SendOptions`].
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn send_with<C: Command>(
        &self,
        command: C,
        options: SendOptions,
    ) -> Result<CommandId> {
        let mut cx = self.cx();
        let id = cx.send_with(command, options)?;
        cx.commit().await?;

        Ok(id)
    }

    /// Schedules a command for a wall time with `app.send_at(job, midnight).await?`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send_with`].
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn send_at<C: Command>(&self, command: C, at: SystemTime) -> Result<CommandId> {
        self.send_with(command, SendOptions::new().at(at)).await
    }

    /// Schedules a command after a delay with `app.send_after(job, delay).await?`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send_with`].
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn send_after<C: Command>(&self, command: C, delay: Duration) -> Result<CommandId> {
        self.send_with(command, SendOptions::new().after(delay))
            .await
    }

    /// Submits a batch and returns IDs in input order, as in `app.send_all([a, b]).await?`.
    /// A journal batch is limited to 8 MiB including bodies, sources, topics and keys.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::send`] without admitting a partial batch.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn send_all<C: Command>(
        &self,
        commands: impl IntoIterator<Item = C>,
    ) -> Result<Vec<CommandId>> {
        let mut cx = self.cx();
        let ids = cx.send_all(commands)?;
        if !ids.is_empty() {
            cx.commit().await?;
        }

        Ok(ids)
    }

    /// Publishes to current subscribers with `app.publish(ReportBuilt { id }).await?`.
    /// The journal retains durable events even without subscribers.
    ///
    /// # Errors
    ///
    /// Returns an error if encoding, admission or storage fails.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn publish<E: Event>(&self, event: E) -> Result<()> {
        let mut cx = self.cx();
        cx.publish(event)?;
        if !E::DURABLE {
            // The event is already in memory.
            return Ok(());
        }

        cx.commit().await
    }

    /// Submits a durable command once while the journal retains its original.
    /// For example, use `app.submit_once(job, Submission::new("report", key)).await?`.
    ///
    /// ```compile_fail
    /// use kelson_message::{Command, Dispatcher, Submission};
    /// #[derive(Command, serde::Serialize, serde::Deserialize)]
    /// #[command(topic = "cache.warm", durable = false)]
    /// struct Warm;
    /// let app = Dispatcher::new("jobs");
    /// drop(app.submit_once(Warm, Submission::new("cache", "all")));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error without a journal, for a conflicting fingerprint or if submission fails.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn submit_once<C: Command>(&self, command: C, sub: Submission) -> Result<Submitted> {
        const {
            assert!(C::DURABLE, "submit_once requires a durable command");
        }

        self.app.submit_once(command, sub).await
    }

    /// Queues a durable command in the caller's transaction.
    /// The ID is provisional until the caller commits. See [`Cx::write_in`] for transaction
    /// requirements and failure handling. To schedule a command, stage it with
    /// [`Cx::send_with`] on `app.cx()` and call `cx.write_in(&mut tx).await?`.
    ///
    /// ```no_run
    /// use kelson_message::{Command, CommandId, Dispatcher, Result, sqlx};
    ///
    /// #[derive(Command, serde::Serialize, serde::Deserialize)]
    /// #[command(topic = "order.ship")]
    /// struct Ship { id: i64 }
    ///
    /// async fn place(app: &Dispatcher, pool: &sqlx::PgPool, id: i64) -> Result<CommandId> {
    ///     let mut tx = pool.begin().await?;
    ///     sqlx::query("INSERT INTO orders(id) VALUES ($1)").bind(id).execute(&mut *tx).await?;
    ///     let job = app.send_in(&mut tx, Ship { id }).await?;
    ///     tx.commit().await?;
    ///     Ok(job)
    /// }
    /// ```
    ///
    /// ```compile_fail,E0080
    /// use kelson_message::{Command, Dispatcher, sqlx};
    /// #[derive(Command, serde::Serialize, serde::Deserialize)]
    /// #[command(topic = "cache.warm", durable = false)]
    /// struct Warm;
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> kelson_message::Result<()> {
    /// # let mut tx = sqlx::PgPool::connect_lazy("postgres://localhost/shop")?.begin().await?;
    /// Dispatcher::new("jobs").send_in(&mut tx, Warm).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error for a missing handler, encoding failure or any [`Cx::write_in`] error.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(feature = "postgres")]
    pub async fn send_in<C: Command>(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        command: C,
    ) -> Result<CommandId> {
        const {
            assert!(C::DURABLE, "send_in requires a durable command");
        }

        self.app.postgres()?;

        let mut cx = self.cx();
        let id = cx.send(command)?;
        cx.write_in(tx).await?;

        Ok(id)
    }

    /// Publishes a durable event with `app.publish_in(&mut tx, event).await?`.
    /// See [`Cx::write_in`] for transaction requirements and failure handling.
    ///
    /// ```compile_fail,E0080
    /// use kelson_message::{Event, Dispatcher, sqlx};
    /// #[derive(Event, serde::Serialize, serde::Deserialize)]
    /// #[event(topic = "report.progress", durable = false)]
    /// struct Progress;
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> kelson_message::Result<()> {
    /// # let mut tx = sqlx::PgPool::connect_lazy("postgres://localhost/shop")?.begin().await?;
    /// Dispatcher::new("jobs").publish_in(&mut tx, Progress).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an encoding error or any [`Cx::write_in`] error.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(feature = "postgres")]
    pub async fn publish_in<E: Event>(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        event: E,
    ) -> Result<()> {
        const {
            assert!(E::DURABLE, "publish_in requires a durable event");
        }

        self.app.postgres()?;

        let mut cx = self.cx();
        cx.publish(event)?;

        cx.write_in(tx).await
    }

    /// Invokes a request handler directly, as in `let report = app.call(GetReport).await?;`.
    /// The 30-second deadline covers the handler slot, execution and waiting to start a write.
    /// Once writing starts, the call waits for confirmation even if the deadline passes.
    ///
    /// # Errors
    ///
    /// Returns an error on failed admission, routing, execution or commit.
    ///
    /// # Panics
    ///
    /// Polling a timeout requires a Tokio runtime with time enabled.
    pub async fn call<R: Request>(&self, request: R) -> Result<R::Reply> {
        self.cx().call(request).await
    }

    /// Prepares both queues with `let worker = app.worker().await?;`.
    ///
    /// # Errors
    ///
    /// Returns an error if journal registration fails.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn worker(&self) -> Result<Worker> {
        self.app.start().await?;

        Ok(Settings::new(self.app.clone()).into_worker())
    }

    /// Runs available work and follow-ups in both queues with `let done = app.drain().await?;`.
    /// Returns after running handlers finish without waiting for future schedules or retries.
    ///
    /// # Errors
    ///
    /// Returns an error on closed admission, concurrent execution or store failure.
    ///
    /// # Panics
    ///
    /// Spawning handlers or polling timers requires a Tokio runtime with time enabled.
    pub async fn drain(&self) -> Result<Vec<Delivery>> {
        let _permit = self.app.admit()?;
        self.app.start().await?;

        drive(&Settings::new(self.app.clone()), None).await
    }

    /// Looks up a command in either queue with `app.status(id).await?`.
    /// Memory retains the last 10,000 completed command states.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal cannot register or read a command.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn status(&self, id: CommandId) -> Result<Option<Status>> {
        self.app.status(id).await
    }

    /// Cancels queued work or signals its running handler with `app.cancel(id).await?`.
    /// A cancellation request alone does not release a running job's key.
    /// A PostgreSQL worker on another server receives the request at lease renewal.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` for an unknown ID or an error on store failure.
    ///
    /// # Panics
    ///
    /// Polling a timeout requires a Tokio runtime with time enabled.
    pub async fn cancel(&self, id: CommandId) -> Result<CancelDecision> {
        self.app.cancel(id).await
    }

    /// Releases a blocked key in either queue with `app.release_dead("mail", id).await?`.
    /// The delivery stays dead.
    ///
    /// # Errors
    ///
    /// Returns an error if the delivery holds no key or the store fails.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    pub async fn release_dead(&self, group: &str, id: CommandId) -> Result<()> {
        self.app.release_dead(group, id).await
    }

    /// Lists deliveries from one journal group with `app.jobs(JobQuery::new("mail")).await?`.
    /// Continue from the last sequence using [`JobQuery::after`]. A PostgreSQL transaction
    /// can commit an earlier sequence later. Restart the query to include those deliveries.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal is missing or cannot serve the query.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub async fn jobs(&self, query: JobQuery) -> Result<Vec<Job>> {
        self.app.journal().await?.jobs(query).await
    }

    /// Reads the journal's subscription backlog with `app.subscriptions().await?`.
    /// This includes routes missing from the current program.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal is missing or cannot serve the query.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub async fn subscriptions(&self) -> Result<Vec<SubscriptionInfo>> {
        self.app.subscriptions().await
    }

    /// Requeues a dead journal delivery in place with `app.retry_dead("mail", id).await?`.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no retryable delivery, another job holds the key or the journal
    /// fails.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub async fn retry_dead(&self, group: &str, id: CommandId) -> Result<()> {
        self.app.journal().await?.retry_dead(group, id).await
    }

    /// Queues retained events for one subscriber with `app.replay(&mail,
    /// Replay::new(10..=80)).await?`. Returns the number queued and leaves completed deliveries
    /// alone unless requested.
    ///
    /// Split large replays into smaller sequence ranges. SQLite applies each call in one
    /// transaction. Other journal calls can time out until it commits. PostgreSQL allows five
    /// seconds per lock wait and 30 seconds for the operation before commit, with no automatic
    /// retry.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown or incompatible subscription or a journal failure.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub async fn replay(&self, subscription: &Subscription, replay: Replay) -> Result<usize> {
        self.app.journal().await?.replay(subscription, replay).await
    }

    /// Discards outstanding work and returns its count with
    /// `app.remove_subscription(&mail).await?`. Remove the handler from every server first.
    /// Until cleanup, `status` reports discarded commands as `Cancelled`, `cancel`
    /// returns `TooLate` and `jobs` omits them.
    ///
    /// PostgreSQL checks only the calling server's configuration. A handler still running
    /// elsewhere stops receiving new messages until its server restarts and registers again.
    ///
    /// PostgreSQL allows five seconds per lock wait and 30 seconds for the operation before
    /// commit. If the operation times out, the journal rolls it back without retrying.
    ///
    /// # Errors
    ///
    /// Returns an error for a configured, running or unknown subscription or a journal failure.
    ///
    /// # Panics
    ///
    /// Journal operations require a Tokio runtime with time enabled.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub async fn remove_subscription(&self, subscription: &Subscription) -> Result<usize> {
        self.app.remove_subscription(subscription).await
    }
}

impl fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dispatcher")
            .field("source", &self.app.source)
            .field("group", &self.app.group)
            .finish_non_exhaustive()
    }
}
