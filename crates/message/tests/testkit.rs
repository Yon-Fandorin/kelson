//! Checks what a stub made with `handler_fn` receives and returns.

use kelson_message::{
    Command, CommandId, Dispatcher, Handler, Request, Result, testkit::handler_fn,
};
use serde::{Deserialize, Serialize};

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.schedule", response = CommandId)]
struct Schedule(u8);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build")]
struct Build(u8);

#[tokio::test]
async fn a_stub_gets_the_context_and_the_message_and_returns_its_reply() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    app.handle::<Build>(handler_fn(|_, _| Ok(())))?;
    let schedule = handler_fn(|cx, Schedule(month)| cx.send(Build(month)));

    let mut cx = app.cx();
    let id = schedule.handle(&mut cx, Schedule(5)).await?;
    let job = cx.outbox().next().unwrap();
    assert_eq!(job.meta.id, id);
    assert_eq!(job.decode::<Build>()?.0, 5);

    Ok(())
}
