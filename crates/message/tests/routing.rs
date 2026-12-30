//! Exercises registration, fan-out, and the slots of each route.

use std::{
    future::pending,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures_util::poll;
use kelson_message::{
    Command, Cx, DEFAULT_APPLICATION_GROUP, DeliveryPolicy, Dispatcher, Error, Event, Handler,
    Kind, Result, Status,
};
use serde::{Deserialize, Serialize};
use tokio::{sync::Notify, task, time};

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build")]
struct Build;

// An application can implement Event manually without changing the command's kind.
impl Event for Build {}

#[derive(Event, Serialize, Deserialize)]
#[event(topic = "report.ready")]
struct Ready;

#[derive(Event, Serialize, Deserialize)]
#[event(topic = "report.ready", version = 2, durable = false)]
struct Progress;

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.cache", durable = false)]
struct Cache;

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.endless", retry(max = 4_294_967_295))]
struct Endless;

struct Reports;

impl Handler<Build> for Reports {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        cx.publish(Ready)?;
        cx.send(Cache)?;

        Ok(())
    }
}

impl Handler<Cache> for Reports {
    async fn handle(&self, _: &mut Cx, _: Cache) -> Result<()> {
        Ok(())
    }
}

impl Handler<Endless> for Reports {
    async fn handle(&self, _: &mut Cx, _: Endless) -> Result<()> {
        Ok(())
    }
}

impl Handler<Ready> for Reports {
    async fn handle(&self, _: &mut Cx, _: Ready) -> Result<()> {
        Ok(())
    }
}

impl Handler<Progress> for Reports {
    async fn handle(&self, _: &mut Cx, _: Progress) -> Result<()> {
        Ok(())
    }
}

#[test]
fn registration_rejects_ambiguous_routes_and_invalid_retries() -> Result<()> {
    let mut app = Dispatcher::new("reports");

    app.handle::<Build>(Reports)?;
    let error = app.subscribe::<Build>("other", Reports).unwrap_err();
    assert_eq!(error.kind(), Kind::AlreadyExists);

    app.subscribe::<Ready>("two", Reports)?;
    let error = app.subscribe::<Ready>("two", Reports).unwrap_err();
    assert_eq!(error.kind(), Kind::AlreadyExists);

    let policy = DeliveryPolicy::default().backoff(Duration::ZERO);
    let error = app.set_policy::<Progress>(policy).unwrap_err();
    assert_eq!(error.kind(), Kind::InvalidArgument);

    let error = app.handle::<Endless>(Reports).unwrap_err();
    assert_eq!(error.kind(), Kind::InvalidArgument);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn success_drains_staged_commands_and_each_matching_subscription() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    app.handle::<Build>(Reports)?;
    app.handle::<Cache>(Reports)?;
    app.subscribe::<Ready>("one", Reports)?;
    app.subscribe::<Ready>("two", Reports)?;
    app.subscribe::<Progress>("other-version", Reports)?;
    let id = app.send(Build).await?;

    let deliveries = app.drain().await?;

    assert_eq!(deliveries.len(), 4);
    let mut groups = Vec::new();
    for delivery in &deliveries[1..] {
        assert_eq!(delivery.status, Status::Succeeded);
        assert_eq!(delivery.meta.causation_id, Some(id));
        assert_eq!(delivery.meta.correlation_id, id);
        groups.push(delivery.group.as_str());
    }

    groups.sort_unstable();
    assert_eq!(groups, [DEFAULT_APPLICATION_GROUP, "one", "two"]);

    Ok(())
}

struct Publish(Arc<Notify>);

impl Handler<Build> for Publish {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        cx.send(Cache)?;
        cx.publish(Ready)?;
        cx.publish(Progress)?;
        self.0.notified().await;

        Err(Error::from_kind(Kind::InvalidArgument))
    }
}

impl Handler<Progress> for Publish {
    async fn handle(&self, _: &mut Cx, _: Progress) -> Result<()> {
        self.0.notify_one();

        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn immediate_events_can_unblock_the_publisher_and_survive_failure() -> Result<()> {
    let gate = Arc::new(Notify::new());
    let mut app = Dispatcher::new("reports");
    app.handle::<Build>(Publish(gate.clone()))?;
    app.handle::<Cache>(Reports)?;
    app.subscribe::<Ready>("one", Reports)?;
    app.subscribe::<Progress>("one", Publish(gate))?;
    app.send(Build).await?;

    let done = time::timeout(Duration::from_secs(1), app.drain())
        .await
        .unwrap()?;

    assert_eq!(done.len(), 2);
    assert_eq!(done[0].meta.version, 2);
    assert_eq!(done[1].status, Status::Dead);

    Ok(())
}

struct Count(Arc<AtomicUsize>);

impl<E: Event> Handler<E> for Count {
    async fn handle(&self, _: &mut Cx, _: E) -> Result<()> {
        self.0.fetch_add(1, Ordering::Relaxed);

        pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn slots_are_independent_per_group_and_version_with_one_overall_limit() -> Result<()> {
    let counts = [(); 3].map(|()| Arc::new(AtomicUsize::new(0)));
    let mut app = Dispatcher::new("reports");
    app.subscribe::<Ready>("one", Count(counts[0].clone()))?;
    app.subscribe::<Ready>("two", Count(counts[1].clone()))?;
    app.subscribe::<Progress>("one", Count(counts[2].clone()))?;

    for _ in 0..11 {
        app.publish(Ready).await?;
        app.publish(Progress).await?;
    }

    let worker = app.worker().await?.concurrency(23);
    let mut run = Box::pin(worker.run());
    assert!(poll!(&mut run).is_pending());
    task::yield_now().await;

    assert_eq!(
        counts.map(|count| count.load(Ordering::Relaxed)),
        [10, 10, 3]
    );

    Ok(())
}
