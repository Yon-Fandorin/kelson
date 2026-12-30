//! Attaches a store and sends each operation to it.

use std::sync::Arc;

use tokio::time::Instant;

use super::{Call, Job, JobQuery, Replay, Retention, Subscription, SubscriptionInfo};
use crate::{
    CancelDecision, Clock, CommandId, MessageKind, Result, Status,
    store::{Accepted, Registration, Submit},
};
#[cfg(feature = "postgres")]
use crate::{
    PgStore,
    postgres::{access, attached::Attached},
};
#[cfg(feature = "sqlite")]
use crate::{SqliteStore, sqlite};

/// A store ready to attach with [`Dispatcher::journal`](crate::Dispatcher::journal).
/// Pass the store directly or convert it with `Journal::from(store)`.
#[derive(Debug)]
pub struct Journal(Source);

#[derive(Debug)]
enum Source {
    #[cfg(feature = "sqlite")]
    Sqlite(SqliteStore),
    #[cfg(feature = "postgres")]
    Postgres(PgStore),
}

#[cfg(feature = "sqlite")]
impl From<SqliteStore> for Journal {
    fn from(store: SqliteStore) -> Self {
        Self(Source::Sqlite(store))
    }
}

#[cfg(feature = "postgres")]
impl From<PgStore> for Journal {
    fn from(store: PgStore) -> Self {
        Self(Source::Postgres(store))
    }
}

// Only attachment claims the SQLite writer. Converting a store must leave it available.
pub enum Backend {
    #[cfg(feature = "sqlite")]
    Sqlite(Arc<SqliteStore>),
    #[cfg(feature = "postgres")]
    Postgres(Arc<Attached>),
}

impl Backend {
    pub fn new(journal: Journal) -> Result<Self> {
        match journal.0 {
            #[cfg(feature = "sqlite")]
            Source::Sqlite(store) => sqlite::own(store).map(Self::Sqlite),
            #[cfg(feature = "postgres")]
            Source::Postgres(store) => Ok(Self::Postgres(Arc::new(Attached::new(store.into())))),
        }
    }

    pub async fn attach(
        &self,
        started: Instant,
        clock: Arc<dyn Clock>,
        routes: Vec<Registration>,
    ) -> Result<()> {
        match self {
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => {
                sqlite::access(store, started)
                    .attach(Arc::new(move || clock.wall_time()), routes)
                    .await
            },
            #[cfg(feature = "postgres")]
            Self::Postgres(pg) => {
                // First use registers independently, even if the caller drops its send.
                pg.set_clock(clock);
                let store = pg.store.clone();

                tokio::spawn(async move { access::register(&store, started, &routes).await })
                    .await?
            },
        }
    }

    pub fn access(&self, started: Instant) -> Access<'_> {
        match self {
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => Access::Sqlite(sqlite::access(store, started)),
            #[cfg(feature = "postgres")]
            Self::Postgres(store) => Access::Postgres(access::Access::new(store, started)),
        }
    }

    pub async fn prune(&self, retention: Retention) -> Result<()> {
        match self {
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => sqlite::prune(store, retention).await,
            #[cfg(feature = "postgres")]
            Self::Postgres(pg) => access::prune(&pg.store, retention).await,
        }
    }
}

pub enum Access<'a> {
    #[cfg(feature = "sqlite")]
    Sqlite(sqlite::Access<'a>),
    #[cfg(feature = "postgres")]
    Postgres(access::Access<'a>),
}

// Keep the feature switches in one match for all operations on the application pool.
macro_rules! forward {
    ($name:ident($($arg:ident: $ty:ty),* $(,)?) -> $output:ty) => {
        pub async fn $name(self, $($arg: $ty),*) -> Result<$output> {
            match self {
                #[cfg(feature = "sqlite")]
                Self::Sqlite(access) => access.$name($($arg),*).await,
                #[cfg(feature = "postgres")]
                Self::Postgres(access) => access.$name($($arg),*).await,
            }
        }
    };
}

impl Access<'_> {
    forward!(
        submit(
            call: Option<Call>,
            request: Submit,
            committed: impl FnOnce() -> Result<()> + Send + 'static,
        ) -> Accepted
    );
    forward!(status(id: CommandId) -> Option<Status>);
    forward!(
        cancel(
            id: CommandId,
            notify: impl FnOnce(Option<CancelDecision>) + Send + 'static,
        ) -> Option<CancelDecision>
    );
    forward!(release_dead(group: &str, id: CommandId) -> ());
    forward!(jobs(query: JobQuery) -> Vec<Job>);
    forward!(subscriptions() -> Vec<(SubscriptionInfo, MessageKind)>);
    forward!(retry_dead(group: &str, id: CommandId) -> ());
    forward!(replay(subscription: &Subscription, replay: Replay) -> usize);
    forward!(remove(subscription: &Subscription, active: Option<MessageKind>) -> usize);
}
