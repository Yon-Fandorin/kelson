use std::{sync::Arc, time::Duration};

use futures_util::poll;
use sqlx::{query, query_scalar};
use tokio::{
    sync::Notify,
    task::yield_now,
    time::{self, Instant, timeout},
};

use super::support::{retry_key, slots};
use crate::{
    Cx, Dispatcher, Handler, Message, PgStore, Result, Status,
    dispatch::Dispatch,
    journal::Backend,
    lifecycle::Lifecycle,
    postgres::{
        lease::{TTL, renew},
        lock,
        tests::{
            fixture,
            support::{waiting, warnings},
        },
    },
    store::Store,
    tests::{Build, Ignore, SECOND},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn shutdown_warns_once_when_it_stops_waiting_for_memory_follow_ups() -> Result<()> {
    #[derive(crate::Command, serde::Serialize, serde::Deserialize)]
    #[command(topic = "cache.warm", durable = false)]
    struct Warm;

    struct Forward;

    impl Handler<Warm> for Forward {
        async fn handle(&self, cx: &mut Cx, _: Warm) -> Result<()> {
            cx.send(Build { id: 1 })?;

            Ok(())
        }
    }

    fixture::installed(async |pool| {
        let mut service = Lifecycle::new();
        let mut app = Dispatcher::new("jobs");
        app.lifecycle(service.handle())?;
        app.journal(PgStore::open(pool.clone()).await?)?;
        app.handle::<Build>(Ignore)?;
        app.handle::<Warm>(Forward)?;
        service.mark_ready();

        let mut lock = pool.begin().await?;
        app.send_in(&mut lock, Build { id: 1 }).await?;
        let job = app.send(Warm).await?;
        let runner = app.worker().await?;
        let run = runner.run();

        tokio::pin!(run);
        let (_guard, count) = warnings("durable follow-ups from memory");
        tokio::select! {
            result = &mut run => panic!("early return: {result:?}"),
            wait = timeout(3 * SECOND, waiting(&mut lock, lock::KEY)) => wait??,
        }

        let drain = service.quiesce();
        assert!(poll!(&mut run).is_pending());
        // A final claim reply would restart the shutdown grace period.
        tokio::select! {
            result = &mut run => panic!("early return: {result:?}"),
            _ = Dispatch::of(&app).driver.journal.admission.lock() => {},
        }

        assert_eq!(count(), 0);
        time::pause();
        time::advance(6 * SECOND).await;
        time::resume();
        timeout(2 * SECOND, run).await??;
        drain.wait().await;
        assert_eq!(count(), 1);

        lock.rollback().await?;
        while app.status(job).await? != Some(Status::Succeeded) {
            yield_now().await;
        }

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn shutdown_bounds_a_stalled_claim_and_return_separately() -> Result<()> {
    fixture::installed(async |pool| {
        let mut service = Lifecycle::new();
        let mut app = Dispatcher::new("jobs");
        app.lifecycle(service.handle())?;
        app.journal(PgStore::open(pool).await?)?;
        app.handle::<Build>(Ignore)?;
        service.mark_ready();
        let runner = app.worker().await?;
        let Some(Backend::Postgres(w)) = &Dispatch::of(&app).journal else {
            unreachable!()
        };

        app.send(Build { id: 1 }).await?;
        let claim = w.claim(slots(1), 1).await?.claimed.pop().unwrap();
        let a = w.store.worker().acquire().await?;
        let b = w.store.worker().acquire().await?;
        w.release(claim.lease);

        // An application transaction can append without waiting for unrelated returns.
        let mut tx = w.store.pool.begin().await?;
        timeout(SECOND, app.send_in(&mut tx, Build { id: 2 })).await??;
        tx.rollback().await?;

        let run = runner.run();
        tokio::pin!(run);
        assert!(poll!(&mut run).is_pending());
        let drain = service.quiesce();
        assert!(poll!(&mut run).is_pending());

        let admission = &Dispatch::of(&app).driver.journal.admission;
        time::pause();
        time::advance(4 * SECOND).await;
        assert!(poll!(&mut run).is_pending());
        assert!(admission.try_lock().is_err());
        time::advance(2 * SECOND).await;
        assert!(poll!(&mut run).is_pending());
        assert!(admission.try_lock().is_ok());
        time::advance(4 * SECOND).await;
        assert!(poll!(&mut run).is_pending());
        time::advance(2 * SECOND).await;
        time::resume();
        timeout(SECOND, run).await??;
        timeout(SECOND, drain.wait()).await?;
        drop((a, b));
        timeout(2 * SECOND, w.flush()).await??;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn shutdown_follows_renewals_and_returns_aborted_leases_before_exiting() -> Result<()> {
    struct Hold(Arc<Notify>, Arc<Notify>);

    impl Handler<Build> for Hold {
        async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
            self.0.notify_one();
            self.1.notified().await;

            Ok(())
        }
    }

    for renewed in [true, false] {
        fixture::installed(async |pool| {
            let started = Arc::new(Notify::new());
            let resume = Arc::new(Notify::new());
            let mut service = Lifecycle::new();
            let mut app = Dispatcher::new("jobs");
            app.lifecycle(service.handle())?;
            app.journal(PgStore::open(pool.clone()).await?)?;
            app.handle::<Build>(Hold(started.clone(), resume.clone()))?;
            service.mark_ready();

            let id = app.send(Build { id: 1 }).await?;
            let runner = app.worker().await?;
            let Some(Backend::Postgres(w)) = &Dispatch::of(&app).journal else {
                unreachable!()
            };

            let run = runner.run();
            tokio::pin!(run);
            tokio::select! {
                result = &mut run => panic!("early return: {result:?}"),
                () = started.notified() => {},
            }

            w.shared.held().values_mut().next().unwrap().until = Instant::now() + 2 * SECOND;
            let drain = service.quiesce();
            assert!(poll!(&mut run).is_pending());

            let mut lock = pool.begin().await?;
            if renewed {
                renew(&w.store, &w.shared).await?;
            } else {
                // Hold the return until the cancelled task has dropped its lease.
                query("SELECT FROM kelson_message.deliveries FOR UPDATE")
                    .execute(&mut *lock)
                    .await?;
            }

            time::pause();
            time::advance(3 * SECOND).await;
            time::resume();
            assert!(timeout(Duration::from_millis(150), &mut run).await.is_err());

            lock.rollback().await?;
            if renewed {
                resume.notify_one();
            }

            timeout(2 * SECOND, run).await??;
            drain.wait().await;

            let expected = if renewed {
                Status::Succeeded
            } else {
                Status::Pending
            };

            assert_eq!(app.status(id).await?, Some(expected));
            assert!(w.shared.held().is_empty());

            Ok(())
        })
        .await?;
    }

    Ok(())
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn shutdown_bounds_settlement_by_the_confirmed_lease() -> Result<()> {
    struct Save(bool);

    impl Handler<Build> for Save {
        async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
            if self.0 {
                query("INSERT INTO work VALUES (1)")
                    .execute(cx.tx().await?)
                    .await?;
            }

            Ok(())
        }
    }

    for (transactional, deferred) in [(false, false), (false, true), (true, false)] {
        fixture::installed(async |pool| {
            query("CREATE TABLE work(id int)").execute(&pool).await?;
            let mut service = Lifecycle::new();
            let mut app = Dispatcher::new("jobs");
            app.lifecycle(service.handle())?;
            app.journal(PgStore::open(pool.clone()).await?)?;
            app.handle::<Build>(Save(transactional))?;
            service.mark_ready();

            let job = Build { id: 1 };
            let key = job.key().unwrap();
            let id = app.send(job).await?;
            let runner = app.worker().await?;
            let Some(Backend::Postgres(w)) = &Dispatch::of(&app).journal else {
                unreachable!()
            };

            let mut lock = pool.begin().await?;
            lock::lock(&mut lock, [key.as_bytes()]).await?;

            let run = runner.run();
            tokio::pin!(run);
            tokio::select! {
                result = &mut run => panic!("early return: {result:?}"),
                wait = timeout(3 * SECOND, async {
                    if deferred {
                        retry_key(&mut lock, None).await?;

                        Ok(())
                    } else {
                        waiting(&mut lock, lock::KEY).await
                    }
                }) => wait??,
            }

            time::pause();
            w.shared.held().values_mut().next().unwrap().until = Instant::now() + 8 * SECOND;
            let drain = service.quiesce();
            assert!(poll!(&mut run).is_pending());

            // Only the result remains, even when it owns the handler transaction.
            w.shared.held().values_mut().next().unwrap().until = Instant::now() + TTL;
            time::advance(7 * SECOND).await;
            assert!(poll!(&mut run).is_pending());
            time::advance(2 * SECOND).await;
            time::resume();
            timeout(SECOND, run).await??;
            timeout(SECOND, drain.wait()).await?;
            assert!(w.shared.held().is_empty());
            assert_eq!(app.status(id).await?, Some(Status::Pending));

            lock.rollback().await?;
            assert_eq!(
                query_scalar::<_, i64>("SELECT count(*) FROM work")
                    .fetch_one(&pool)
                    .await?,
                0
            );

            Ok(())
        })
        .await?;
    }

    Ok(())
}
