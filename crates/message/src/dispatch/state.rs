//! Configuration, queues and first use that a dispatcher shares with its clones and workers.

use std::{any::TypeId, collections::HashMap, sync::Arc};

use kelson_time::Clock;
use tokio::{sync::OnceCell, time};

use super::{
    request::Call,
    route::{Route, Routes},
};
use crate::{
    DeliveryPolicy, Error, History, Kind, Result, lifecycle, memory::Memory, worker::Driver,
};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use crate::{
    journal::Backend,
    store::{LOCK_WAIT, Registration},
};

/// Default consumer group for `app.handle::<BuildReport>(Reports)?`.
pub const DEFAULT_APPLICATION_GROUP: &str = "application";

pub struct Dispatch {
    pub source: String,
    pub clock: Arc<dyn Clock>,
    pub memory: Arc<Memory>,
    pub driver: Driver,
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub journal: Option<Backend>,
    pub routes: Routes,
    pub group: String,
    pub policies: HashMap<TypeId, DeliveryPolicy>,
    pub requests: HashMap<(&'static str, u32), Call>,
    pub lifecycle: Option<lifecycle::Handle>,
    pub history: Option<History>,
    started: OnceCell<()>,
}

impl Dispatch {
    pub fn new(source: &str, clock: Arc<dyn Clock>, routes: Routes) -> Arc<Self> {
        Arc::new(Self::build(source, clock, routes))
    }

    #[cfg(all(test, feature = "sqlite"))]
    pub async fn with_journal(
        source: &str,
        clock: Arc<dyn Clock>,
        routes: Routes,
        store: crate::SqliteStore,
    ) -> Result<Arc<Self>> {
        let mut app = Self::build(source, clock, routes);
        app.journal = Some(Backend::new(store.into())?);
        app.start().await?;

        Ok(Arc::new(app))
    }

    fn build(source: &str, clock: Arc<dyn Clock>, routes: Routes) -> Self {
        let memory = Memory::new(clock.clone(), routes.iter().map(Route::registration));

        Self {
            source: source.to_owned(),
            clock,
            memory: Arc::new(memory),
            driver: Driver::default(),
            #[cfg(any(feature = "sqlite", feature = "postgres"))]
            journal: None,
            routes,
            group: DEFAULT_APPLICATION_GROUP.to_owned(),
            policies: HashMap::new(),
            requests: HashMap::new(),
            lifecycle: None,
            history: None,
            started: OnceCell::new(),
        }
    }

    pub fn is_started(&self) -> bool {
        self.started.initialized()
    }

    pub async fn start(&self) -> Result<time::Instant> {
        let started = time::Instant::now();
        if self.started.initialized() {
            return Ok(started);
        }

        let init = self.started.get_or_try_init(|| async {
            #[cfg(any(feature = "sqlite", feature = "postgres"))]
            if let Some(store) = &self.journal {
                store
                    .attach(started, self.clock.clone(), self.registrations().collect())
                    .await?;
            }

            Ok::<_, Error>(())
        });

        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        if self.journal.is_some() {
            // Another caller may already be waiting for the first registration.
            time::timeout_at(started + LOCK_WAIT, init)
                .await
                .map_err(|_| {
                    Error::from_kind(Kind::Unavailable).context("journal registration timed out")
                })??;

            return Ok(started);
        }

        init.await?;

        Ok(started)
    }

    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub fn registrations(&self) -> impl Iterator<Item = Registration> {
        self.routes
            .iter()
            .filter(|r| r.durable)
            .map(Route::registration)
    }

    pub fn admit(&self) -> Result<Option<Arc<lifecycle::Permit>>> {
        self.lifecycle
            .as_ref()
            .map(|h| {
                h.try_admit().map(Arc::new).ok_or_else(|| {
                    Error::from_kind(Kind::Unavailable).context("message admission is closed")
                })
            })
            .transpose()
    }

    pub fn has_journal(&self) -> bool {
        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        {
            self.journal.is_some()
        }

        #[cfg(not(any(feature = "sqlite", feature = "postgres")))]
        {
            false
        }
    }
}
