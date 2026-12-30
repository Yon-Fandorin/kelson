//! Exercises how one attempt starts, fails, expires, and stops.

use std::{future::pending, sync::Arc, time::Duration};

use futures_util::poll;
use kelson_message::{
    CancelDecision, Command, Cx, DeliveryPolicy, Dispatcher, Error, Handler, Kind, Result, Retry,
    SendOptions, Status,
};
use serde::{Deserialize, Serialize};
use tokio::{sync::Notify, task, time};

const SECOND: Duration = Duration::from_secs(1);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build", key = id)]
struct Build {
    id: u32,
}

fn dispatcher(handler: impl Handler<Build>, policy: DeliveryPolicy) -> Result<Dispatcher> {
    let mut app = Dispatcher::new("reports");
    app.set_policy::<Build>(policy)?;
    app.handle::<Build>(handler)?;

    Ok(app)
}

struct Fail;

impl Handler<Build> for Fail {
    #[expect(
        clippy::panic,
        reason = "Simulates a handler panic on the first attempt."
    )]
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        if cx.meta().attempt == 1 {
            panic!("handler failure");
        }

        Err(Error::from_kind(Kind::Unavailable))
    }
}

#[tokio::test(start_paused = true)]
async fn panic_retries_once_and_the_last_failure_keeps_its_classification() -> Result<()> {
    let app = dispatcher(Fail, DeliveryPolicy::default().max_retries(1))?;
    app.send(Build { id: 0 }).await?;

    let first = app.drain().await?;

    assert_eq!(first[0].status, Status::Failed);
    assert_eq!(first[0].delay, Some(SECOND));
    assert_eq!(first[0].error.as_ref().unwrap().kind, Kind::Internal);
    assert!(app.drain().await?.is_empty());

    time::advance(SECOND).await;
    let retry = app.drain().await?;

    assert_eq!(retry[0].meta.attempt, 2);
    assert_eq!(retry[0].retry, Some(Retry::Backoff));
    assert_eq!(retry[0].status, Status::Dead);
    assert_eq!(retry[0].delay, None);

    Ok(())
}

struct Hold;

impl Handler<Build> for Hold {
    async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
        pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn command_expiry_precedes_the_attempt_timeout() -> Result<()> {
    let policy = DeliveryPolicy::default().attempt_timeout(Some(2 * SECOND));
    let app = dispatcher(Hold, policy)?;
    let options = SendOptions::new().expires_after(SECOND);
    app.send_with(Build { id: 1 }, options).await?;
    app.send(Build { id: 2 }).await?;

    let results = time::timeout(3 * SECOND, app.drain()).await.unwrap()?;

    assert_eq!(results[0].status, Status::Expired);
    assert_eq!(results[1].status, Status::Failed);
    assert_eq!(
        results[1].error.as_ref().unwrap().kind,
        Kind::DeadlineExceeded
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn dropping_the_loop_keeps_the_lease_until_the_task_exits() -> Result<()> {
    let app = dispatcher(Hold, DeliveryPolicy::default())?;
    let id = app.send(Build { id: 0 }).await?;

    let mut drain = Box::pin(app.drain());
    assert!(poll!(&mut drain).is_pending());
    task::yield_now().await;

    drop(drain);
    assert_eq!(app.status(id).await?, Some(Status::Running));
    task::yield_now().await;
    assert_eq!(app.status(id).await?, Some(Status::Pending));

    Ok(())
}

struct Resume {
    wake: Arc<Notify>,
    resumed: Arc<Notify>,
}

impl Handler<Build> for Resume {
    async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
        self.wake.notified().await;
        self.resumed.notify_one();

        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn deadlines_are_checked_before_resuming_the_handler() -> Result<()> {
    for (options, expected) in [
        (SendOptions::new(), Status::Failed),
        (SendOptions::new().expires_after(SECOND), Status::Expired),
    ] {
        let wake = Arc::new(Notify::new());
        let resumed = Arc::new(Notify::new());
        let handler = Resume {
            wake: wake.clone(),
            resumed: resumed.clone(),
        };
        let policy = DeliveryPolicy::default().attempt_timeout(Some(SECOND));
        let app = dispatcher(handler, policy)?;
        app.send_with(Build { id: 0 }, options).await?;

        let mut drain = Box::pin(app.drain());
        assert!(poll!(&mut drain).is_pending());
        task::yield_now().await;

        time::advance(2 * SECOND).await;
        wake.notify_one();
        let result = time::timeout(SECOND, drain).await.unwrap()?;

        assert_eq!(result[0].status, expected);
        assert!(poll!(Box::pin(resumed.notified())).is_pending());
    }

    Ok(())
}

struct Fault;

impl Drop for Fault {
    #[expect(
        clippy::panic,
        reason = "Simulates a panic when the worker drops a handler."
    )]
    fn drop(&mut self) {
        panic!("handler destructor")
    }
}

struct Faulty;

impl Handler<Build> for Faulty {
    async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
        let _fault = Fault;
        pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_panicking_destructor_cannot_hold_leases_or_change_expiry() -> Result<()> {
    let policy = DeliveryPolicy::default().attempt_timeout(Some(SECOND));
    let app = dispatcher(Faulty, policy)?;
    let options = SendOptions::new().expires_after(SECOND);
    app.send_with(Build { id: 10 }, options).await?;
    let done = time::timeout(2 * SECOND, app.drain()).await.unwrap()?;

    assert_eq!(done[0].status, Status::Expired);

    let ids = app.send_all((0..3).map(|id| Build { id })).await?;
    let mut drain = Box::pin(app.drain());
    assert!(poll!(&mut drain).is_pending());
    task::yield_now().await;

    drop(drain);
    task::yield_now().await;

    for id in ids {
        assert_eq!(app.status(id).await?, Some(Status::Pending));
    }

    Ok(())
}

struct Stop(Arc<Notify>);

impl Handler<Build> for Stop {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        cx.cancelled().await;
        self.0.notify_one();

        Err(Error::from_kind(Kind::Cancelled))
    }
}

#[tokio::test(start_paused = true)]
async fn cancellation_reaches_the_running_context() -> Result<()> {
    let observed = Arc::new(Notify::new());
    let app = dispatcher(Stop(observed.clone()), DeliveryPolicy::default())?;
    let id = app.send(Build { id: 1 }).await?;

    let mut drain = Box::pin(app.drain());
    assert!(poll!(&mut drain).is_pending());
    task::yield_now().await;

    assert_eq!(app.cancel(id).await?, CancelDecision::Requested);
    let done = time::timeout(SECOND, drain).await.unwrap()?;

    assert_eq!(done[0].status, Status::Cancelled);
    assert!(poll!(Box::pin(observed.notified())).is_ready());

    Ok(())
}
