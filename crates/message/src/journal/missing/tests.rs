use std::time::Duration;

use sqlx::query;

use crate::{
    Dispatcher, PgStore, Result,
    dispatch::Dispatch,
    postgres::tests::{fixture, support::warnings},
    tests::{Build, Ignore, Time},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn missing_handlers_warn_only_after_an_hour() -> Result<()> {
    fixture::installed(async |pool| {
        let mut worker = Dispatcher::new("worker");
        worker.journal(PgStore::open(pool.clone()).await?)?;
        worker.handle::<Build>(Ignore)?;
        worker.send(Build { id: 1 }).await?;

        let clock = Time::default();
        clock.advance(Duration::from_secs(3601));
        let mut web = Dispatcher::with_clock("web", clock);
        web.journal(PgStore::open(pool.clone()).await?)?;
        let (_guard, count) = warnings("no local handler");

        for (seconds, expected) in [(1_i64, 0), (0, 1)] {
            query("UPDATE kelson_message.messages SET appended = $1")
                .bind(seconds * 1_000_000_000)
                .execute(&pool)
                .await?;
            for app in [Dispatch::of(&web), Dispatch::of(&worker)] {
                app.warn_missing(app.journal.as_ref().unwrap()).await?;
            }

            assert_eq!(count(), expected);
        }

        Ok(())
    })
    .await
}
