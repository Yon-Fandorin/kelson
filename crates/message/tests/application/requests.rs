use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use kelson_message::{
    Cx, DeliveryPolicy, Dispatcher, Error, Handler, Kind, Request, Result, SendOptions, Status,
};
use serde::{Deserialize, Serialize};

use super::fixture::{Build, Read, Remaining, Reports, SECOND, build};

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.preview", response = ())]
struct Preview;

impl Handler<Preview> for Reports {
    async fn handle(&self, cx: &mut Cx, _: Preview) -> Result<()> {
        assert_eq!(cx.call(Read(4)).await?, 4);
        cx.send(build(6))?;

        Err(Error::from_kind(Kind::InvalidArgument))
    }
}

#[tokio::test(start_paused = true)]
async fn a_nested_call_commits_independently_and_stream_items_survive_failure() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    app.set_policy::<Build>(
        DeliveryPolicy::default().attempt_timeout(Some(Duration::from_millis(250))),
    )?;
    app.handle::<Build>(Reports)?;
    app.handle::<Remaining>(Reports)?;
    app.handle::<Read>(Reports)?;
    app.handle::<Preview>(Reports)?;
    let log = app.record_history()?;

    assert_eq!(
        app.call(Preview).await.unwrap_err().kind(),
        Kind::InvalidArgument
    );

    let mut cx = app.cx();
    cx.emit(9_u32)?;
    assert_eq!(cx.emitted::<u32>().copied().collect::<Vec<_>>(), [9]);

    let value = Arc::new(AtomicU32::default());
    let receive = value.clone();
    assert!(
        cx.call_stream(Read(5), move |item| receive.store(item, Ordering::Relaxed))
            .await
            .is_err()
    );
    assert_eq!(value.load(Ordering::Relaxed), 5);

    assert_eq!(
        app.call(Read(0)).await.unwrap_err().kind(),
        Kind::DeadlineExceeded
    );

    assert_eq!(log.entries().len(), 1);
    assert_eq!(log.entries()[0].decode::<Build>()?.month, 4);
    assert_eq!(app.drain().await?.len(), 1);

    app.send_with(build(8), SendOptions::new().expires_after(60 * SECOND))
        .await?;
    let done = app.drain().await?;

    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|item| item.status == Status::Succeeded));

    Ok(())
}
