//! Checks elapsed time during encoding, request handling and journal admission.

use std::{sync::Arc, time::Duration};

#[cfg(feature = "sqlite")]
use futures_util::poll;
#[cfg(feature = "sqlite")]
use kelson_message::SqliteStore;
use kelson_message::{Cx, Dispatcher, Handler, Kind, Request, Result, Status};
#[cfg(feature = "sqlite")]
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
#[cfg(feature = "sqlite")]
use tempfile::tempdir;

use super::fixture::{Manual, Reports, Slow};

#[tokio::test]
async fn time_spent_encoding_counts_toward_the_delay_even_when_wall_time_stalls() -> Result<()> {
    let clock = Manual::start();
    let mut app = Dispatcher::with_clock("reports", clock.clone());
    app.handle::<Slow>(Reports)?;

    let id = app
        .send_after(Slow { clock: Some(clock) }, Duration::from_secs(5))
        .await?;
    let done = app.drain().await?;

    assert_eq!(done.len(), 1);
    assert_eq!(app.status(id).await?, Some(Status::Succeeded));

    Ok(())
}

#[derive(Request, Serialize, Deserialize)]
#[request(method = "reports.preview", response = ())]
struct Preview(u32);

impl Handler<Preview> for Arc<Manual> {
    async fn handle(&self, cx: &mut Cx, Preview(seconds): Preview) -> Result<()> {
        cx.send(Slow { clock: None })?;
        self.advance(seconds);

        Ok(())
    }
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn the_writer_checks_the_request_clock_before_starting_without_a_poll() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("jobs");
    let clock = Manual::start();
    let mut app = Dispatcher::with_clock("reports", clock.clone());
    app.journal(SqliteStore::open(&path).await?)?;
    app.handle::<Slow>(Reports)?;
    app.handle::<Preview>(clock.clone())?;
    let _worker = app.worker().await?;
    let db = Connection::open(path.join("data/journal.sqlite3"))?;
    db.execute_batch("BEGIN IMMEDIATE")?;

    let mut call = Box::pin(app.call(Preview(0)));
    assert!(poll!(&mut call).is_pending());
    clock.advance(31);
    drop(db);

    assert!(app.drain().await?.is_empty());
    assert_eq!(call.await.unwrap_err().kind(), Kind::DeadlineExceeded);

    Ok(())
}

#[tokio::test]
async fn a_request_that_overruns_its_deadline_in_the_last_poll_discards_outputs() -> Result<()> {
    let clock = Manual::start();
    let mut app = Dispatcher::with_clock("reports", clock.clone());
    app.handle::<Slow>(Reports)?;
    app.handle::<Preview>(clock)?;
    let log = app.record_history()?;

    assert_eq!(
        app.call(Preview(31)).await.unwrap_err().kind(),
        Kind::DeadlineExceeded
    );
    assert!(log.entries().is_empty());

    Ok(())
}
