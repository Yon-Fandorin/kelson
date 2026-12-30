use std::{
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::UNIX_EPOCH,
};

use futures_util::poll;
use serde::{Deserialize, Serialize};
use tokio::{sync::Notify, task, time};

use crate::{
    CancelDecision, Command, CommandId, Cx, DeliveryPolicy, Handler, Queue, Result, Status,
    dispatch::{Dispatch, Routes},
    sqlite::{access, open_with_clock},
    store::Store,
    tests::{APP, Build, SECOND, Time, tempdir},
    worker::{Settings, drive, drive_with},
};

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.local", durable = false, concurrency = 1)]
struct Local(u32);

struct Forward(Arc<AtomicUsize>);

impl Handler<Local> for Forward {
    async fn handle(&self, cx: &mut Cx, Local(step): Local) -> Result<()> {
        if step == 0 {
            self.0.fetch_add(1, Ordering::Relaxed);
            cx.send(Build { id: 1 })?;
        }

        Ok(())
    }
}

struct Return;

impl Handler<Build> for Return {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        cx.send(Local(1))?;

        Ok(())
    }
}

fn forwarding_routes(calls: Arc<AtomicUsize>) -> Result<Routes> {
    let mut routes = Routes::default();
    routes.register::<Local>(APP, Forward(calls), DeliveryPolicy::default())?;
    routes.register::<Build>(APP, Return, DeliveryPolicy::default())?;

    Ok(routes)
}

fn enqueue_local(app: &Dispatch) -> Result<CommandId> {
    Ok(app
        .memory
        .enqueue(vec![app.encode(Local(0), None, Default::default())?])?[0]
        .id)
}

#[tokio::test]
async fn drain_follows_a_memory_command_to_sqlite_and_back() -> Result<()> {
    let dir = tempdir()?;
    let store = open_with_clock(dir.path(), true, Arc::new(|| UNIX_EPOCH)).await?;
    let app = Dispatch::with_journal(
        "test",
        Arc::new(Time::default()),
        forwarding_routes(Arc::default())?,
        store.clone(),
    )
    .await?;
    let root = enqueue_local(&app)?;
    let worker = Settings::new(app);

    let done = time::timeout(5 * SECOND, drive(&worker, None))
        .await
        .unwrap()?;

    assert_eq!(done.len(), 3);
    assert!(
        done.iter()
            .all(|d| d.status == Status::Succeeded && d.meta.correlation_id == root)
    );

    let journal = done.iter().find(|d| d.queue == Queue::Journal).unwrap();
    assert_eq!(journal.meta.causation_id, Some(root));
    assert!(
        done.iter()
            .any(|d| d.queue == Queue::Memory && d.meta.causation_id == Some(journal.meta.id))
    );
    assert!(
        time::timeout(5 * SECOND, drive(&worker, None))
            .await
            .unwrap()?
            .is_empty()
    );

    Ok(())
}

#[tokio::test]
async fn dropping_the_worker_cannot_requeue_a_handed_off_memory_command() -> Result<()> {
    let dir = tempdir()?;
    let armed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(Notify::new());
    let resume = Arc::new(Barrier::new(2));
    let clock = {
        let armed = armed.clone();
        let entered = entered.clone();
        let resume = resume.clone();
        Arc::new(move || {
            if armed.swap(false, Ordering::Relaxed) {
                entered.notify_one();
                resume.wait();
            }

            UNIX_EPOCH
        })
    };
    let store = open_with_clock(dir.path(), true, clock.clone()).await?;
    let calls = Arc::new(AtomicUsize::new(0));
    let routes = forwarding_routes(calls.clone())?;
    let app = Dispatch::new("test", Arc::new(Time::default()), routes);
    access(&store, time::Instant::now())
        .attach(clock, app.registrations().collect())
        .await?;
    let root = enqueue_local(&app)?;
    let worker = Settings::new(app.clone());
    let shared = Arc::new(store.clone());

    let mut run = Box::pin(drive_with(&worker, Some(&shared), None));
    assert!(poll!(&mut run).is_pending());

    // Let the initial claim go through before stopping the writer inside the append.
    store.next_ready(vec![]).await?;
    armed.store(true, Ordering::Relaxed);
    tokio::select! {
        result = &mut run => panic!("early return: {result:?}"),
        result = time::timeout(5*SECOND,entered.notified()) => result.unwrap(),
    }

    let second = enqueue_local(&app)?;
    assert!(poll!(&mut run).is_pending());
    task::yield_now().await;
    let waiting = app.memory.status(second);
    let _ = app.memory.cancel(second).await;
    drop(run);

    let status = app.memory.status(root);
    let cancel = app.memory.cancel(root).await;
    let settled = app.memory.changed().notified();
    resume.wait();

    assert_eq!(waiting, Some(Status::Pending));
    assert_eq!(status, Some(Status::Running));
    assert_eq!(cancel?, Some(CancelDecision::TooLate));

    time::timeout(5 * SECOND, settled).await.unwrap();
    assert_eq!(app.memory.status(root), Some(Status::Succeeded));

    let done = time::timeout(5 * SECOND, drive_with(&worker, Some(&shared), None))
        .await
        .unwrap()?;

    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(done.len(), 2);
    assert_eq!(done.iter().filter(|d| d.queue == Queue::Journal).count(), 1);

    Ok(())
}
