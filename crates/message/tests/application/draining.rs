use futures_util::poll;
use kelson_message::{
    CancelDecision, DeliveryPolicy, Dispatcher, Kind, OnExhausted, Queue, Result, Status,
};
use tokio::time;

use super::fixture::{Build, Done, Reports, SECOND, Started, build};

#[tokio::test(start_paused = true)]
async fn draining_follows_success_but_never_waits_for_retry_or_snooze() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    app.handle::<Build>(Reports)?;
    app.subscribe::<Done>("mail", Reports)?;
    let log = app.record_history()?;

    let ids = app.send_all([build(1), build(3)]).await?;
    let first = app.drain().await?;

    assert_eq!(first.len(), 2);
    assert_eq!(app.status(ids[0]).await?, Some(Status::Failed));
    assert_eq!(app.status(ids[1]).await?, Some(Status::Snoozed));
    assert!(app.drain().await?.is_empty());
    assert_eq!(log.entries().len(), 3);
    assert!(log.entries()[2].is::<Started>());

    time::advance(2 * SECOND).await;
    let next = app.drain().await?;

    assert_eq!(next.len(), 3);
    assert!(
        next.iter()
            .any(|d| d.meta.id == ids[1] && d.meta.attempt == 1)
    );
    let success = next.iter().find(|d| d.meta.id == ids[0]).unwrap();
    assert_eq!(success.meta.attempt, 2);

    let event = log.entries().pop().unwrap();
    assert_eq!(event.decode::<Done>()?.0, 1);
    assert_eq!(event.meta.causation_id, Some(ids[0]));
    assert_eq!(event.queue(), Some(Queue::Memory));
    assert_eq!(log.deliveries().len(), 5);

    Ok(())
}

#[tokio::test]
async fn a_blocked_key_holds_later_jobs_until_explicit_release() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    app.set_policy::<Build>(DeliveryPolicy::default().on_exhausted(OnExhausted::Block))?;
    app.set_application_group("build")?;
    app.handle::<Build>(Reports)?;

    let ids = app.send_all([build(2), build(2), build(4)]).await?;
    assert_eq!(app.drain().await?.len(), 2);
    assert_eq!(app.status(ids[1]).await?, Some(Status::Pending));
    assert_eq!(app.cancel(ids[0]).await?, CancelDecision::TooLate);

    app.release_dead("build", ids[0]).await?;
    assert_eq!(app.drain().await?[0].meta.id, ids[1]);
    assert_eq!(app.status(ids[0]).await?, Some(Status::Dead));

    Ok(())
}

#[tokio::test]
async fn an_independent_send_survives_the_failure_of_its_caller() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    let history = app.record_history()?;
    app.handle::<Build>(Reports)?;

    app.send(build(7)).await?;
    let done = app.drain().await?;

    assert_eq!(done.len(), 2);
    let entries = history.entries();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[1].decode::<Build>()?.month, 4);
    assert_eq!(entries[2].decode::<Done>()?.0, 4);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_second_worker_cannot_drain_a_running_app() -> Result<()> {
    let app = Dispatcher::new("reports");
    let worker = app.worker().await?;
    let mut first = Box::pin(worker.run());
    assert!(poll!(&mut first).is_pending());

    let error = app.drain().await.unwrap_err();
    assert_eq!(error.kind(), Kind::FailedPrecondition);

    drop(first);
    assert!(app.drain().await?.is_empty());

    Ok(())
}
