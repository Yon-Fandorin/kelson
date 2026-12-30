use std::{
    path::Path,
    pin::Pin,
    sync::{Arc, atomic::Ordering::Relaxed},
    task::{Context, Poll, Waker},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use kelson_time::Clock as _;
use rusqlite::Connection;
use tempfile::TempDir;
use tokio::task::spawn_blocking;
use uuid::Uuid;

use super::super::{SqliteStore, open_with_clock};
use crate::{
    Error, MessageKind, Meta, Ordering, Result, Status,
    sqlite::{journal::Journal, space},
    store::{Claim, Commit, Entry, Finish, Lease, Outcome, Registration, Slots, Store, Submit},
    tests::{Time, tempdir},
};

pub const GROUP: &str = "application";
pub const TOPIC: &str = "report.build";

pub struct Fixture {
    pub store: SqliteStore,
    pub dir: TempDir,
    pub clock: Arc<Time>,
}

impl Fixture {
    pub async fn new() -> Self {
        Self::with_route(command_route()).await
    }

    pub async fn with_route(route: Registration) -> Self {
        let dir = tempdir().unwrap();
        let clock = Arc::new(Time::default());
        let store = open(dir.path(), true, clock.clone()).await.unwrap();
        register(&store, vec![route]).await.unwrap();

        Self { store, dir, clock }
    }

    pub fn advance(&self, duration: Duration) {
        self.clock.advance(duration);
    }

    pub async fn restart(self) -> Self {
        close(self.store).await.unwrap();
        let store = open(self.dir.path(), false, self.clock.clone())
            .await
            .unwrap();

        Self { store, ..self }
    }

    pub fn db(&self) -> Connection {
        Connection::open(self.dir.path().join("data/journal.sqlite3")).unwrap()
    }

    pub async fn put(&self, messages: Vec<Entry>) {
        self.store.submit(new(messages)).await.unwrap();
    }

    pub async fn take(&self, group: &str) -> Claim {
        self.take_slot(slots(group)).await
    }

    pub async fn take_slot(&self, slot: Slots) -> Claim {
        let mut batch = self.store.claim(vec![slot], 1).await.unwrap();
        assert_eq!(batch.claimed.len(), 1);

        batch.claimed.pop().unwrap()
    }

    pub async fn finish(&self, lease: Lease, outcome: Outcome) -> Status {
        self.complete(lease, outcome, false).await
    }

    pub async fn complete(&self, lease: Lease, outcome: Outcome, block_key: bool) -> Status {
        let results = self
            .store
            .finish(vec![Finish {
                lease,
                block_key,
                outcome,
            }])
            .await
            .unwrap();
        let [Commit::Stored { status, .. }] = results[..] else {
            panic!("{results:?}")
        };

        status
    }

    pub async fn status(&self, n: u128) -> Option<Status> {
        self.store.call(id(n), Journal::status).await.unwrap()
    }
}

pub async fn open(path: &Path, create: bool, clock: Arc<Time>) -> Result<SqliteStore> {
    open_with_clock(path, create, Arc::new(move || clock.wall_time())).await
}

pub fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

pub fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

pub fn command_route() -> Registration {
    Registration {
        kind: MessageKind::Command,
        ..subscription(GROUP)
    }
}

pub fn subscription(group: &str) -> Registration {
    Registration {
        kind: MessageKind::Event,
        group: group.into(),
        topic: TOPIC,
        version: 1,
        ordering: Ordering::Key,
    }
}

pub fn slots(group: &str) -> Slots {
    Slots {
        route: 0,
        kind: if group == GROUP {
            MessageKind::Command
        } else {
            MessageKind::Event
        },
        group: group.into(),
        topic: TOPIC,
        version: 1,
        available: 10,
    }
}

pub fn command(n: u128) -> Entry {
    Entry {
        meta: Meta {
            id: id(n),
            source: "test".into(),
            topic: TOPIC,
            version: 1,
            key: Some("a".into()),
            seq: None,
            time: UNIX_EPOCH,
            correlation_id: id(42),
            causation_id: Some(id(43)),
            attempt: 1,
        },
        kind: MessageKind::Command,
        message_type: None,
        queue: None,
        history: None,
        target: Some(GROUP.into()),
        visible_at: None,
        expires_at: None,
        body: Arc::from(b"{}".as_slice()),
    }
}

pub fn event(n: u128) -> Entry {
    Entry {
        kind: MessageKind::Event,
        target: None,
        ..command(n)
    }
}

pub fn new(messages: Vec<Entry>) -> Submit {
    Submit::New {
        messages,
        once: None,
        max_outstanding: None,
    }
}

pub fn success() -> Outcome {
    Outcome::Succeeded(vec![])
}

pub fn dead() -> Outcome {
    Outcome::Dead {
        error: Arc::new(Error::msg("failed").to_record()),
    }
}

pub async fn close(store: SqliteStore) -> Result<()> {
    drop(store.tx);
    if let Some(thread) = Arc::into_inner(store.thread) {
        spawn_blocking(move || thread.join())
            .await?
            .map_err(|_| Error::msg("journal writer panicked"))?;
    }

    Ok(())
}

pub async fn register(store: &SqliteStore, routes: Vec<Registration>) -> Result<()> {
    store.call(routes, Journal::register).await
}

pub fn disk_space(store: &SqliteStore, free: u64, total: u64) {
    let paused = store.low_space.load(Relaxed);
    store
        .low_space
        .store(space::paused(paused, free, total, None), Relaxed);
}

pub fn poll<F: Future>(task: Pin<&mut F>) -> Poll<F::Output> {
    task.poll(&mut Context::from_waker(Waker::noop()))
}
