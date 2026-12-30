use std::sync::Arc;

use kelson_message::{
    CancelDecision, Cx, Dispatcher, Handler, Kind, Result, Status, lifecycle::Lifecycle,
};
use tokio::{sync::Notify, time};

use super::fixture::{Build, Read, Reports, SECOND, build};

struct Hold(Arc<Notify>);

impl Handler<Build> for Hold {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        self.0.notify_one();
        cx.cancelled().await;

        Ok(())
    }
}

#[tokio::test]
async fn graceful_stop_waits_for_running_work_and_rejects_new_commands() -> Result<()> {
    let mut service = Lifecycle::new();
    let mut app = Dispatcher::new("reports");
    let entered = Arc::new(Notify::new());
    app.lifecycle(service.handle())?;
    app.handle::<Build>(Hold(entered.clone()))?;
    let worker = app
        .worker()
        .await?
        .concurrency(1)
        .poll_interval(60 * SECOND);
    let run = tokio::spawn(async move { worker.run().await });

    service.mark_ready();
    let id = app.send(build(1)).await?;
    time::timeout(3 * SECOND, entered.notified()).await.unwrap();

    let drain = service.quiesce();
    assert_eq!(
        app.send(build(2)).await.unwrap_err().kind(),
        Kind::Unavailable
    );
    assert_eq!(app.cancel(id).await?, CancelDecision::Requested);

    time::timeout(3 * SECOND, run).await.unwrap()??;
    drain.wait().await;
    assert_eq!(app.status(id).await?, Some(Status::Cancelled));

    Ok(())
}

struct FinishCall {
    entered: Arc<Notify>,
    resume: Arc<Notify>,
}

impl Handler<Build> for FinishCall {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        self.entered.notify_one();
        self.resume.notified().await;

        assert!(
            matches!(cx.dispatcher().send(build(5)).await, Err(error) if error.kind() == Kind::Unavailable)
        );
        assert_eq!(cx.call(Read(4)).await?, 4);

        Ok(())
    }
}

#[tokio::test]
async fn closing_drain_allows_nested_calls_but_leaves_memory_follow_ups_pending() -> Result<()> {
    let mut service = Lifecycle::new();
    let mut app = Dispatcher::new("reports");
    let entered = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    app.lifecycle(service.handle())?;
    app.handle::<Read>(Reports)?;
    app.handle::<Build>(FinishCall {
        entered: entered.clone(),
        resume: resume.clone(),
    })?;
    let log = app.record_history()?;
    service.mark_ready();

    app.send(build(1)).await?;
    let next = app.send(build(1)).await?;

    let (done, ()) = time::timeout(3 * SECOND, async {
        tokio::join!(app.drain(), async {
            entered.notified().await;
            let drain = service.quiesce();
            resume.notify_one();
            drain.wait().await;
        })
    })
    .await
    .unwrap();

    let done = done?;

    assert_eq!(done.len(), 1);
    assert_eq!(done[0].status, Status::Succeeded);
    assert_eq!(app.status(next).await?, Some(Status::Pending));

    let follow_up = log.entries().last().unwrap().meta.id;
    assert_ne!(follow_up, next);
    assert_eq!(app.status(follow_up).await?, Some(Status::Pending));

    Ok(())
}
