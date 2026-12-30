//! Checks the derive paths and policy defaults as an application sees them.

use std::{num::NonZeroU32, time::Duration};

use kelson_message::{
    Command, Cx, DeliveryPolicy, Event, Handler, Message, MessageKind, OnExhausted, Ordering,
    Request, Result,
};
use serde::{Deserialize, Serialize};

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build", key = id)]
struct Build {
    id: u64,
}

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "cache.warm", durable = false, retry(max = 0))]
struct Warm;

#[derive(Event, Serialize, Deserialize)]
#[event(topic = "report.built", version = 2, concurrency = 3, durable = false)]
struct Built;

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.get", response = u64, stream = String)]
struct Get;

struct Reports;

impl Handler<Get> for Reports {
    async fn handle(&self, cx: &mut Cx, _: Get) -> Result<u64> {
        Ok(cx.meta().seq.unwrap_or_default())
    }
}

#[test]
fn derives_keep_route_options_and_reply_types() {
    fn check_handler<M: Request<Reply = u64, Stream = String>>(_: impl Handler<M>) {}

    check_handler::<Get>(Reports);
    assert_eq!(Get::KIND, MessageKind::Request);
    assert_eq!(Get::TOPIC, "report.get");
    assert_eq!(Build::KIND, MessageKind::Command);
    assert_eq!(Build { id: 42 }.key().as_deref(), Some("42"));
    assert_eq!(Built::KIND, MessageKind::Event);
    assert_eq!(Built::VERSION, 2);
    assert_eq!(Built::CONCURRENCY, 3);
    assert_eq!(
        (<Build as Message>::DURABLE, Warm::DURABLE, Built::DURABLE),
        (true, false, false)
    );
}

#[test]
fn type_overrides_preserve_the_other_defaults() {
    assert_eq!(Build::CONCURRENCY, 10);
    let policy = DeliveryPolicy::for_message::<Build>();
    assert_eq!(policy.max_retries, 25);
    assert_eq!(policy.max_retries, DeliveryPolicy::default().max_retries);
    assert_eq!(policy.backoff, Duration::from_secs(1));
    assert_eq!(policy.max_delay, Duration::from_hours(6));
    assert_eq!(policy.attempt_timeout, None);
    assert_eq!(policy.warn_after, Some(Duration::from_mins(5)));
    assert_eq!(policy.max_interruptions, NonZeroU32::new(3));
    assert_eq!(policy.on_exhausted, OnExhausted::Skip);
    assert_eq!(policy.ordering, Ordering::Key);

    let policy = DeliveryPolicy::for_message::<Warm>().on_exhausted(OnExhausted::Block);
    assert_eq!(policy.max_retries, 0);
    assert_eq!(policy.on_exhausted, OnExhausted::Block);
    assert_eq!(policy.max_delay, Duration::from_hours(6));
}

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report/build%", version = 2)]
struct Encoded(u64);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report/send")]
struct SendReport(u64);

impl Handler<Encoded> for Reports {
    async fn handle(&self, _: &mut Cx, _: Encoded) -> Result<()> {
        Ok(())
    }
}

#[test]
fn a_staged_message_keeps_its_schema_and_original_type() -> Result<()> {
    let mut app = kelson_message::Dispatcher::new("reports");
    app.handle::<Encoded>(Reports)?;
    let mut cx = app.cx();
    cx.send(Encoded(357912))?;

    let entry = cx.outbox().next().unwrap();
    drop(cx);

    assert_eq!(entry.meta.topic, Encoded::TOPIC);
    assert_eq!(entry.meta.dataschema(), "urn:kelson:report%2Fbuild%25:2");
    assert_eq!(entry.decode::<Encoded>()?.0, 357912);
    let error = entry.decode::<SendReport>().err().unwrap();
    assert_eq!(error.kind(), kelson_message::Kind::InvalidArgument);
    assert!(!format!("{entry:?}").contains("357912"));

    Ok(())
}
