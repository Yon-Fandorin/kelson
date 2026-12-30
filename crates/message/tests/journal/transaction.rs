//! Exercises handler writes through the application API with a real PostgreSQL journal.

use std::{num::NonZeroU32, sync::Arc, time::Duration};

use futures_util::future::BoxFuture;
#[cfg(feature = "sqlite")]
use kelson_message::SqliteStore;
use kelson_message::{
    CancelDecision, Command, CommandId, Cx, DeliveryPolicy, Dispatcher, Error, Handler, Kind,
    PgStore, Queue, Result, Status,
    lifecycle::Lifecycle,
    sqlx::{Connection, PgPool, query, query_as, query_scalar, raw_sql},
};
use serde::{Deserialize, Serialize};
#[cfg(feature = "sqlite")]
use tempfile::tempdir;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Barrier,
    task::{JoinHandle, yield_now},
    time::{self, timeout},
};

use crate::{
    fixture,
    reports::{Build, Built, Reports, Warm},
    request::Preview,
};

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.mail")]
struct Mail;

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "missing")]
struct Missing;

struct Save<F>(F);

impl<F> Handler<Build> for Save<F>
where
    F: Fn(&mut Cx) -> BoxFuture<'_, Result<()>> + Send + Sync + 'static,
{
    async fn handle(&self, cx: &mut Cx, job: Build) -> Result<()> {
        let xid: String =
            query_scalar("INSERT INTO reports VALUES ($1) RETURNING pg_current_xact_id()::text")
                .bind(i64::from(job.month))
                .fetch_one(cx.tx().await?)
                .await?;
        let again: String = query_scalar("SELECT pg_current_xact_id()::text")
            .fetch_one(cx.tx().await?)
            .await?;
        assert_eq!(xid, again);
        cx.publish(Built(job.month))?;
        cx.send(Mail)?;
        cx.send(Warm)?;
        (self.0)(cx).await
    }
}

fn complete(_: &mut Cx) -> BoxFuture<'_, Result<()>> {
    Box::pin(async { Ok(()) })
}

fn pause(gate: Arc<Barrier>, cancel: bool) -> impl Fn(&mut Cx) -> BoxFuture<'_, Result<()>> {
    move |cx| {
        let gate = gate.clone();
        Box::pin(async move {
            if cx.meta().attempt == 1 {
                gate.wait().await;
                if cancel {
                    cx.cancelled().await;

                    return Err(Error::from_kind(Kind::Cancelled));
                }

                gate.wait().await;
            }

            Ok(())
        })
    }
}

impl Handler<Mail> for Reports {
    async fn handle(&self, _: &mut Cx, _: Mail) -> Result<()> {
        Ok(())
    }
}

struct Archive;

impl Handler<Built> for Archive {
    async fn handle(&self, cx: &mut Cx, _: Built) -> Result<()> {
        let (isolation, path, idle): (String, String, String) = query_as(
            "SELECT current_setting('transaction_isolation'), current_setting('search_path'),
                    current_setting('idle_in_transaction_session_timeout')",
        )
        .fetch_one(cx.tx().await?)
        .await?;
        assert_eq!(isolation, "read committed");
        assert_eq!(path, "public, pg_catalog");
        assert_eq!(idle, "2min");

        let mut point = cx.tx().await?.begin().await?;
        query("INSERT INTO reports VALUES (-1)")
            .execute(&mut *point)
            .await?;
        point.rollback().await?;

        Ok(())
    }
}

async fn setup(pool: &PgPool) -> Result<()> {
    query("CREATE TABLE reports (month bigint)")
        .execute(pool)
        .await?;

    Ok(())
}

async fn worker(
    pool: PgPool,
    save: impl Fn(&mut Cx) -> BoxFuture<'_, Result<()>> + Send + Sync + 'static,
    policy: DeliveryPolicy,
) -> Result<Dispatcher> {
    let mut app = Dispatcher::new("jobs");
    app.journal(PgStore::open(pool).await?)?;
    app.set_policy::<Build>(policy)?;
    app.handle::<Build>(Save(save))?;
    app.handle::<Warm>(Reports)?;
    app.handle::<Mail>(Reports)?;

    Ok(app)
}

fn once() -> DeliveryPolicy {
    DeliveryPolicy::default()
        .max_retries(0)
        .max_interruptions(NonZeroU32::new(1))
}

async fn check(pool: &PgPool, id: CommandId, status: &str, written: i64) -> Result<()> {
    let actual: (String, i64, i64, i64) = query_as(
        "SELECT d.state, (SELECT count(*) FROM reports),
            (SELECT count(*) FROM kelson_message.messages WHERE causation_id=$1 AND kind='event'),
            (SELECT count(*) FROM kelson_message.messages WHERE causation_id=$1 AND kind='command')
         FROM kelson_message.deliveries d JOIN kelson_message.messages m USING(seq) WHERE m.id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    assert_eq!(actual, (status.to_owned(), written, written, written));

    Ok(())
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn one_slot_commits_handler_outputs_and_history() -> Result<()> {
    fixture::installed(async |pool| {
        setup(&pool).await?;
        // The trigger must see the handler's search path at COMMIT.
        raw_sql(
            "CREATE FUNCTION verify_path() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN PERFORM 1 FROM reports; RETURN NEW; END $$;
                 CREATE CONSTRAINT TRIGGER verify_path AFTER INSERT ON reports
                 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION verify_path()",
        )
        .execute(&pool)
        .await?;
        let single = fixture::single(&pool);
        raw_sql(
            "SET default_transaction_isolation = 'serializable';
             SET search_path = public, pg_catalog;
             SET idle_in_transaction_session_timeout = '2min'",
        )
        .execute(&single)
        .await?;

        let mut app = worker(single.clone(), complete, once()).await?;
        app.subscribe::<Built>("archive", Archive)?;
        let log = app.record_history()?;

        let id = app.send(Build { month: 1 }).await?;
        let done = timeout(Duration::from_secs(5), app.drain()).await??;
        assert_eq!(done.len(), 4);
        assert!(
            done.iter().all(|d| d.status == Status::Succeeded),
            "{done:?}"
        );

        check(&pool, id, "done", 1).await?;
        assert_eq!(log.deliveries().len(), 4);
        assert_eq!(log.entries().len(), 4);
        assert_eq!(log.entries()[1].meta.causation_id, Some(id));
        assert_eq!(log.entries()[3].queue(), Some(Queue::Memory));
        timeout(Duration::from_secs(2), single.close()).await?;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn failed_attempts_leave_only_their_outcome() -> Result<()> {
    fixture::installed(async |pool| {
        setup(&pool).await?;
        let single = fixture::single(&pool);
        let pid = || query_scalar::<_, i32>("SELECT pg_backend_pid()").fetch_one(&single);
        let original = pid().await?;

        type Action = fn(&mut Cx) -> BoxFuture<'_, Result<()>>;
        let cases: [(&str, Action); 5] = [
            ("fail", |_| {
                Box::pin(async { Err(Error::from_kind(Kind::Unavailable)) })
            }),
            ("panic", |_| {
                Box::pin(async { panic!("handler panicked after writing") })
            }),
            ("ignore", |cx| {
                Box::pin(async move {
                    assert!(query("SELECT 1/0").execute(cx.tx().await?).await.is_err());

                    Ok(())
                })
            }),
            ("reject", |cx| {
                Box::pin(async move { cx.send(Missing).map(drop) })
            }),
            ("snooze", |cx| {
                Box::pin(async move { cx.snooze(Duration::from_mins(5)) })
            }),
        ];

        for (index, (case, save)) in cases.into_iter().enumerate() {
            let mut app = worker(single.clone(), save, once()).await?;
            let log = app.record_history()?;
            let id = app
                .send(Build {
                    month: index as u32,
                })
                .await?;
            let done = app.drain().await?;
            assert_eq!(done.len(), 1);
            assert_eq!(log.entries().len(), 1);
            let (status, stored) = if case == "snooze" {
                (Status::Snoozed, "snoozed")
            } else {
                (Status::Dead, "dead")
            };

            assert_eq!(done[0].status, status);
            check(&pool, id, stored, 0).await?;

            assert_eq!(pid().await?, original);
            if case == "ignore" {
                let contexts = &done[0].error.as_ref().unwrap().contexts;
                assert!(
                    contexts
                        .iter()
                        .any(|s| s.contains("ON CONFLICT or a savepoint"))
                );
            }
        }

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_deferred_violation_names_the_handler_constraint() -> Result<()> {
    fixture::installed(async |pool| {
        raw_sql(
            "CREATE TABLE months(id bigint PRIMARY KEY);
                 CREATE TABLE reports(month bigint CONSTRAINT report_month REFERENCES months
                    DEFERRABLE INITIALLY DEFERRED)",
        )
        .execute(&pool)
        .await?;
        let app = worker(fixture::single(&pool), complete, once()).await?;
        let id = app.send(Build { month: 1 }).await?;
        let done = app.drain().await?;
        let contexts = &done[0].error.as_ref().unwrap().contexts;
        assert!(
            contexts
                .iter()
                .any(|s| s.contains("handler transaction could not commit")
                    && s.contains("23503")
                    && s.contains("report_month")),
            "{contexts:?}"
        );
        check(&pool, id, "dead", 0).await
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn cancellation_and_expiry_at_settlement_roll_back() -> Result<()> {
    fixture::installed(async |pool| {
        setup(&pool).await?;
        let gate = Arc::new(Barrier::new(2));
        for cancel in [true, false] {
            let save = pause(gate.clone(), cancel);
            let app = worker(pool.clone(), save, once()).await?;
            let id = app.send(Build { month: 1 }).await?;
            let control = async {
                gate.wait().await;
                check(&pool, id, "pending", 0).await?;
                if cancel {
                    assert_eq!(app.cancel(id).await?, CancelDecision::Requested);
                } else {
                    // Only the database sees this deadline before settlement.
                    query(
                        "UPDATE kelson_message.deliveries SET expires=0
                           WHERE lease_until IS NOT NULL",
                    )
                    .execute(&pool)
                    .await?;
                    gate.wait().await;
                }

                Ok::<_, Error>(())
            };

            // A lease renewal could otherwise mask a missing local cancellation signal.
            let (done, ()) = timeout(Duration::from_secs(5), async {
                tokio::try_join!(app.drain(), control)
            })
            .await??;
            assert_eq!(done.len(), 1);
            let (status, stored) = if cancel {
                (Status::Cancelled, "cancelled")
            } else {
                (Status::Expired, "expired")
            };

            assert_eq!(done[0].status, status);
            check(&pool, id, stored, 0).await?;
        }

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn only_the_new_owner_can_commit_and_one_interruption_can_end_the_job() -> Result<()> {
    for retry in [true, false] {
        fixture::installed(async |pool| {
            setup(&pool).await?;
            let gate = Arc::new(Barrier::new(2));
            let policy = if retry {
                DeliveryPolicy::default()
            } else {
                once()
            };

            let first = worker(pool.clone(), pause(gate.clone(), false), policy).await?;
            let next = worker(pool.clone(), complete, policy).await?;
            let id = first.send(Build { month: 1 }).await?;
            let take = async {
                gate.wait().await;
                query("UPDATE kelson_message.deliveries SET lease_until=clock_timestamp()")
                    .execute(&pool)
                    .await?;
                let done = next.drain().await?;
                assert_eq!(done.len(), if retry { 3 } else { 1 });
                if !retry {
                    assert_eq!(
                        done[0].error.as_ref().unwrap().contexts,
                        ["too many consecutive interruptions"]
                    );
                }

                gate.wait().await;

                Ok::<_, Error>(())
            };

            let (old, ()) = tokio::try_join!(first.drain(), take)?;
            assert!(old.is_empty());
            check(
                &pool,
                id,
                if retry { "done" } else { "dead" },
                i64::from(retry),
            )
            .await
        })
        .await?;
    }

    Ok(())
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_blocked_query_keeps_its_pool_slot_until_the_lock_is_released() -> Result<()> {
    fixture::installed(async |pool| {
        setup(&pool).await?;
        let single = fixture::single(&pool);
        let app = worker(
            single.clone(),
            |cx| {
                Box::pin(async move {
                    query("SELECT pg_advisory_xact_lock(987)")
                        .execute(cx.tx().await?)
                        .await?;

                    Ok(())
                })
            },
            once(),
        )
        .await?;
        let pid: i32 = query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&single)
            .await?;
        let id = app.send(Build { month: 1 }).await?;
        let mut lock = pool.begin().await?;
        query("SELECT pg_advisory_xact_lock(987)")
            .execute(&mut *lock)
            .await?;

        let drain = tokio::spawn(async move { app.drain().await });
        while !query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM pg_locks WHERE locktype='advisory' AND objid=987
             AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
             AND NOT granted)",
        )
        .fetch_one(&pool)
        .await?
        {
            yield_now().await;
        }

        drain.abort();
        assert!(drain.await.unwrap_err().is_cancelled());

        let probe = query_scalar::<_, i32>("SELECT pg_backend_pid()").fetch_one(&single);
        tokio::pin!(probe);
        assert!(
            timeout(Duration::from_millis(100), &mut probe)
                .await
                .is_err()
        );
        let waiters: Vec<i32> = query_scalar(
            "SELECT pid FROM pg_locks WHERE locktype='advisory' AND objid=987
             AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
             AND NOT granted",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(waiters, [pid]);

        lock.rollback().await?;
        assert_eq!(timeout(Duration::from_secs(2), probe).await??, pid);
        check(&pool, id, "pending", 0).await
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_timed_out_handler_releases_its_transaction() -> Result<()> {
    fixture::installed(async |pool| {
        setup(&pool).await?;
        let single = fixture::single(&pool);
        let gate = Arc::new(Barrier::new(2));
        let policy = once().attempt_timeout(Some(Duration::from_secs(10)));
        let app = worker(single.clone(), pause(gate.clone(), false), policy).await?;
        let id = app.send(Build { month: 1 }).await?;
        let advance = async {
            gate.wait().await;
            time::pause();
            time::advance(Duration::from_secs(11)).await;
            time::resume();
        };

        let (done, ()) = tokio::join!(app.drain(), advance);
        let done = done?;
        assert_eq!(done[0].error.as_ref().unwrap().kind, Kind::DeadlineExceeded);
        check(&pool, id, "dead", 0).await?;
        timeout(Duration::from_secs(2), single.close()).await?;

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn shutdown_waits_for_the_transaction_unless_renewal_reports_a_lost_lease() -> Result<()> {
    for lost in [false, true] {
        fixture::installed(async |pool| {
            setup(&pool).await?;
            let single = fixture::single(&pool);
            let gate = Arc::new(Barrier::new(2));
            let mut app = worker(single.clone(), pause(gate.clone(), false), once()).await?;
            let mut service = Lifecycle::new();
            app.lifecycle(service.handle())?;
            service.mark_ready();
            let id = app.send(Build { month: 1 }).await?;

            let runner = app.worker().await?;
            let stop = async {
                gate.wait().await;
                let drain = service.quiesce();
                if lost {
                    query("UPDATE kelson_message.deliveries SET run=run+1")
                        .execute(&pool)
                        .await?;
                    time::pause();
                    time::advance(Duration::from_secs(20)).await;
                    time::resume();
                } else {
                    gate.wait().await;
                }

                timeout(Duration::from_secs(5), drain.wait()).await?;

                Ok::<_, Error>(())
            };

            tokio::try_join!(runner.run(), stop)?;
            if lost {
                check(&pool, id, "pending", 0).await?;
            } else {
                check(&pool, id, "done", 1).await?;
            }

            timeout(Duration::from_secs(2), single.close()).await?;

            Ok(())
        })
        .await?;
    }

    Ok(())
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn the_running_worker_recovers_after_losing_all_connections() -> Result<()> {
    fixture::installed(async |pool| {
        setup(&pool).await?;
        let single = fixture::single(&pool);
        let gate = Arc::new(Barrier::new(2));
        let policy = DeliveryPolicy::default().backoff(Duration::from_millis(50));
        let mut app = worker(single.clone(), pause(gate.clone(), false), policy).await?;
        let log = app.record_history()?;
        let mut service = Lifecycle::new();
        app.lifecycle(service.handle())?;
        service.mark_ready();
        let id = app.send(Build { month: 1 }).await?;
        let runner = app.worker().await?.poll_interval(Duration::from_millis(20));

        let disrupt = async {
            gate.wait().await;
            let terminated: Vec<bool> = query_scalar(
                "SELECT pg_terminate_backend(pid, 1000) FROM pg_stat_activity
                 WHERE datname=current_database() AND pid<>pg_backend_pid()
                   AND backend_type='client backend'",
            )
            .fetch_all(&pool)
            .await?;
            assert!(terminated.iter().filter(|&&killed| killed).count() >= 2);
            gate.wait().await;
            while log.deliveries().len() < 4 {
                time::sleep(Duration::from_millis(10)).await;
            }

            service.quiesce().wait().await;

            Ok::<_, Error>(())
        };

        timeout(Duration::from_secs(8), async {
            tokio::try_join!(runner.run(), disrupt)
        })
        .await??;

        let done = log.deliveries();
        assert_eq!(done[0].status, Status::Failed);
        assert!(done[1..].iter().all(|d| d.status == Status::Succeeded));
        assert_eq!(done[1].meta.attempt, 2);
        check(&pool, id, "done", 1).await?;
        timeout(Duration::from_secs(2), single.close()).await?;

        Ok(())
    })
    .await
}

// Only the handler's connection goes through the relay. The journal can confirm directly.
async fn cut_commit(single: &PgPool, forward: bool) -> Result<JoinHandle<Result<()>>> {
    let options = single.connect_options();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    single.acquire().await?.close().await?;

    single.set_connect_options(
        (*options)
            .clone()
            .hostaddr(address.ip())
            .port(address.port()),
    );
    let original = options.clone();
    let relay = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await?;
        let mut server = TcpStream::connect((options.get_host(), options.get_port())).await?;
        fixture::relay_commit(&mut client, &mut server, forward).await
    });

    drop(single.acquire().await?);
    single.set_connect_options((*original).clone());

    Ok(relay)
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_lost_commit_and_a_lost_reply_have_different_outcomes() -> Result<()> {
    for forward in [false, true] {
        fixture::installed(async |pool| {
            setup(&pool).await?;
            let single = fixture::single(&pool);
            let policy = DeliveryPolicy::default().backoff(Duration::from_mins(5));
            let mut app = worker(single.clone(), complete, policy).await?;
            let log = app.record_history()?;
            let id = app.send(Build { month: 1 }).await?;
            let relay = cut_commit(&single, forward).await?;
            let done = timeout(Duration::from_secs(5), app.drain()).await??;
            relay.await??;

            if forward {
                assert_eq!(done.len(), 3);
                assert!(done.iter().all(|d| d.status == Status::Succeeded));
                assert_eq!(log.entries().len(), 4);
                check(&pool, id, "done", 1).await?;
            } else {
                assert_eq!(done.len(), 1);
                assert_eq!(done[0].status, Status::Failed);
                assert_eq!(log.entries().len(), 1);
                check(&pool, id, "failed", 0).await?;
                query("UPDATE kelson_message.deliveries SET ready=0")
                    .execute(&pool)
                    .await?;
                let retry = app.drain().await?;
                assert_eq!(retry[0].meta.attempt, 2);
                check(&pool, id, "done", 1).await?;
            }

            timeout(Duration::from_secs(2), single.close()).await?;

            Ok(())
        })
        .await?;
    }

    Ok(())
}

struct RequireDelivery;

impl Handler<Preview> for RequireDelivery {
    async fn handle(&self, cx: &mut Cx, _: Preview) -> Result<()> {
        assert_eq!(cx.tx().await.unwrap_err().kind(), Kind::FailedPrecondition);

        Ok(())
    }
}

impl Handler<Warm> for RequireDelivery {
    async fn handle(&self, cx: &mut Cx, _: Warm) -> Result<()> {
        assert_eq!(cx.tx().await.unwrap_err().kind(), Kind::FailedPrecondition);

        Ok(())
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn attaching_postgres_does_not_give_other_contexts_a_transaction() -> Result<()> {
    fixture::installed(async |pool| {
        let mut app = Dispatcher::new("jobs");
        app.journal(PgStore::open(pool).await?)?;
        app.handle::<Preview>(RequireDelivery)?;
        app.handle::<Warm>(RequireDelivery)?;
        assert_eq!(
            app.cx().tx().await.unwrap_err().kind(),
            Kind::FailedPrecondition
        );
        app.call(Preview(0)).await?;
        app.send(Warm).await?;
        assert_eq!(app.drain().await?[0].status, Status::Succeeded);

        Ok(())
    })
    .await
}

#[cfg(feature = "sqlite")]
impl Handler<Build> for RequireDelivery {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        assert_eq!(cx.tx().await.unwrap_err().kind(), Kind::FailedPrecondition);

        Ok(())
    }
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn sqlite_delivery_has_no_postgres_transaction() -> Result<()> {
    let dir = tempdir()?;
    let mut app = Dispatcher::new("jobs");
    app.journal(SqliteStore::open(dir.path().join("jobs")).await?)?;
    app.handle::<Build>(RequireDelivery)?;
    app.send(Build { month: 1 }).await?;
    assert_eq!(app.drain().await?[0].status, Status::Succeeded);

    Ok(())
}
