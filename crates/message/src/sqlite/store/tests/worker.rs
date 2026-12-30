use std::{
    env, fs,
    future::pending,
    path::PathBuf,
    process::Command,
    sync::Arc,
    time::{Duration, SystemTime},
};

use futures_util::poll;
use kelson_time::SystemClock;
use rusqlite::Connection;
use tokio::{sync::Notify, time, time::timeout};
use tokio_util::sync::CancellationToken;

use super::{
    super::{SqliteStore, open_with_clock},
    fixture::*,
};
use crate::{
    Cx, DeliveryPolicy, Error, Handler, Kind, MessageKind, Queue, Result, Status,
    dispatch::{Dispatch, Routes},
    journal::MAX_BYTES,
    store::{LOCK_WAIT, Registration, Store},
    tests::{Build, Ignore, SECOND, tempdir},
    worker::{Settings, drive},
};

async fn app(
    store: &SqliteStore,
    handler: impl Handler<Build>,
    policy: DeliveryPolicy,
) -> Result<Arc<Dispatch>> {
    let mut routes = Routes::default();
    routes.register::<Build>(GROUP, handler, policy)?;
    Dispatch::with_journal("test", Arc::new(SystemClock), routes, store.clone()).await
}

#[tokio::test]
async fn stopping_during_a_claim_returns_the_lease_before_close() -> Result<()> {
    let f = Fixture::new().await;
    let app = app(&f.store, Ignore, DeliveryPolicy::default()).await?;
    f.put(vec![app.encode(
        Build { id: 1 },
        None,
        Default::default(),
    )?])
    .await;

    let db = f.db();
    db.execute_batch("BEGIN IMMEDIATE")?;
    let worker = Settings::new(app);
    let stop = CancellationToken::new();

    let mut run = Box::pin(drive(&worker, Some(&stop)));
    assert!(poll!(&mut run).is_pending());
    stop.cancel();
    let waiting = poll!(&mut run).is_pending();
    db.execute_batch("ROLLBACK")?;
    assert!(waiting);
    timeout(5 * SECOND, run).await.unwrap()?;

    let pending: i64 = db.query_one("SELECT count(*) FROM deliveries WHERE lease", [], |r| {
        r.get(0)
    })?;

    assert_eq!(pending, 0);

    drop(worker);
    drop(f.store);
    let store = open_with_clock(f.dir.path(), false, Arc::new(SystemTime::now)).await?;
    let batch = store.claim(vec![slots(GROUP)], usize::MAX).await?;
    assert_eq!(
        (batch.claimed[0].lease.run, batch.claimed[0].interruptions),
        (2, 0)
    );

    close(store).await
}

#[derive(Default)]
struct Gates {
    entered: Notify,
    resume: Notify,
    slow: Notify,
    timed_out: CancellationToken,
}

struct Locked(Arc<Gates>);

impl Handler<Build> for Locked {
    async fn handle(&self, _: &mut Cx, msg: Build) -> Result<()> {
        match msg.id {
            1 => {
                self.0.entered.notify_one();
                self.0.resume.notified().await;
            },
            3 => {
                self.0.slow.notify_one();

                return pending().await;
            },
            4 => {
                let _guard = self.0.timed_out.clone().drop_guard();

                return pending().await;
            },
            _ => {},
        }

        Ok(())
    }
}

#[tokio::test]
async fn a_write_lock_does_not_stall_memory_or_handler_deadlines() -> Result<()> {
    let f = Fixture::new().await;
    let gates = Arc::new(Gates::default());
    let app = app(
        &f.store,
        Locked(gates.clone()),
        DeliveryPolicy::default()
            .attempt_timeout(Some(SECOND))
            .max_retries(0),
    )
    .await?;

    let input = |id| app.encode(Build { id }, None, Default::default()).unwrap();
    f.put(vec![input(1), input(4)]).await;
    let worker = Settings::new(app.clone());
    let db = f.db();
    let controller = async {
        gates.entered.notified().await;
        db.execute_batch("BEGIN IMMEDIATE")?;
        gates.resume.notify_one();
        let ids = app.memory.enqueue(vec![input(2), input(3)])?;
        gates.slow.notified().await;
        time::sleep(LOCK_WAIT + Duration::from_millis(50)).await;
        assert!(gates.timed_out.is_cancelled());
        assert_eq!(app.memory.status(ids[0].id), Some(Status::Succeeded));
        assert_eq!(app.memory.status(ids[1].id), Some(Status::Dead));
        db.execute_batch("ROLLBACK")?;

        Ok::<_, Error>(())
    };

    let (done, ()) = timeout(15 * SECOND, async {
        tokio::try_join!(drive(&worker, None), controller)
    })
    .await
    .unwrap()?;
    assert_eq!(done.len(), 4);
    let journal: Vec<_> = done
        .into_iter()
        .filter(|d| d.queue == Queue::Journal)
        .map(|d| d.status)
        .collect();
    assert_eq!(journal, [Status::Succeeded, Status::Dead]);

    let rows = db
        .prepare("SELECT state, run FROM deliveries ORDER BY seq")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(rows, [("done".into(), 1), ("dead".into(), 1)]);

    Ok(())
}

struct HoldSecond(PathBuf);

impl Handler<Build> for HoldSecond {
    async fn handle(&self, _: &mut Cx, msg: Build) -> Result<()> {
        if msg.id == 2 {
            fs::write(self.0.join("running"), [])?;

            return pending().await;
        }

        Ok(())
    }
}

#[tokio::test]
async fn a_killed_writer_recovers_only_unfinished_work() -> Result<()> {
    const CHILD: &str = "KELSON_SQLITE_CRASH_TEST_DIR";
    if let Some(path) = env::var_os(CHILD) {
        let dir = PathBuf::from(path);
        let store = open(&dir, true, Arc::default()).await?;
        let app = app(&store, HoldSecond(dir), DeliveryPolicy::default()).await?;
        let messages = (1..=3)
            .map(|id| app.encode(Build { id }, None, Default::default()))
            .collect::<Result<_>>()?;
        store.submit(new(messages)).await?;
        let worker = Settings {
            limit: 1,
            ..Settings::new(app)
        };

        timeout(20 * SECOND, drive(&worker, None)).await.unwrap()?;
        panic!("the second handler should still be running");
    }

    let dir = tempdir()?;
    let mut child = Command::new(env::current_exe()?)
        .args([
            "--exact",
            "sqlite::store::tests::worker::a_killed_writer_recovers_only_unfinished_work",
        ])
        .env(CHILD, dir.path())
        .spawn()?;
    let ready = timeout(10 * SECOND, async {
        while !dir.path().join("running").exists() {
            assert!(child.try_wait().unwrap().is_none());
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    child.kill()?;
    assert!(!child.wait()?.success());
    ready.unwrap();

    let store = open(dir.path(), false, Arc::default()).await?;
    let db = Connection::open(dir.path().join("data/journal.sqlite3"))?;
    let snapshot = || -> rusqlite::Result<Vec<(String, u32, u32)>> {
        db.prepare("SELECT state, stops, run FROM deliveries ORDER BY seq")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
    };

    assert_eq!(
        snapshot()?,
        [
            ("done".into(), 0, 1),
            ("pending".into(), 1, 1),
            ("pending".into(), 0, 0)
        ]
    );
    let worker = Settings::new(app(&store, Ignore, DeliveryPolicy::default()).await?);
    let done = timeout(5 * SECOND, drive(&worker, None)).await.unwrap()?;
    assert_eq!(done.len(), 2);
    assert_eq!(
        snapshot()?,
        [
            ("done".into(), 0, 1),
            ("done".into(), 0, 2),
            ("done".into(), 0, 1)
        ]
    );

    close(store).await
}

#[derive(crate::Command, serde::Serialize, serde::Deserialize)]
#[command(topic = "report.build", durable = false)]
struct LocalBuild {
    id: u32,
}

#[tokio::test]
async fn old_rows_require_a_matching_kind_even_for_a_memory_route() -> Result<()> {
    for kind in [MessageKind::Event, MessageKind::Command] {
        let f = Fixture::with_route(Registration {
            kind,
            ..command_route()
        })
        .await;
        let mut job = if kind == MessageKind::Event {
            event(1)
        } else {
            command(1)
        };

        job.body = serde_json::to_vec(&LocalBuild { id: 1 })?.into();
        f.put(vec![job]).await;
        let mut routes = Routes::default();
        routes.register::<LocalBuild>(GROUP, Ignore, DeliveryPolicy::default())?;
        let app = Dispatch::with_journal("test", f.clock.clone(), routes, f.store.clone()).await?;
        let worker = Settings::new(app);

        let done = timeout(SECOND, drive(&worker, None)).await.unwrap()?;
        assert_eq!(done.len(), usize::from(kind == MessageKind::Command));
    }

    Ok(())
}

struct Oversized;

impl Handler<Build> for Oversized {
    async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
        Err(Error::from_kind(Kind::Unavailable).context("x".repeat(MAX_BYTES)))
    }
}

#[tokio::test]
async fn a_replaced_retry_reports_the_stored_failure() -> Result<()> {
    let f = Fixture::new().await;
    let app = app(&f.store, Oversized, DeliveryPolicy::default()).await?;
    f.put(vec![app.encode(
        Build { id: 1 },
        None,
        Default::default(),
    )?])
    .await;

    let worker = Settings::new(app);
    let done = timeout(5 * SECOND, drive(&worker, None)).await.unwrap()?;
    assert_eq!(done[0].status, Status::Dead);
    assert_eq!(
        done[0].error.as_ref().unwrap().kind,
        Kind::ResourceExhausted
    );
    assert_eq!(done[0].delay, None);
    assert_eq!(done[0].retry, Some(crate::Retry::Never));

    Ok(())
}
