use std::time::{Duration, UNIX_EPOCH};

use sqlx::{
    AssertSqlSafe, PgConnection, PgPool, Postgres, Row, Transaction, query, query_as, query_scalar,
    raw_sql,
};
use tokio::time::{Instant, sleep};
use tracing::subscriber;
use uuid::Uuid;

use super::fixture;
use crate::{
    Clock, CommandId, Meta, PgStore, Result, Subscription,
    postgres::{
        error::clean,
        lock::{GROUP, TOPIC},
        store::Database,
        submit::{append_locked, lock, submit},
        write::{Policy, write},
    },
    store::{
        Accepted, Entry, Stored, Submit,
        tests::{count_warnings, registrations},
    },
    tests::Time,
};

pub async fn empty(test: impl AsyncFnOnce(PgPool) -> Result<()>) -> Result<()> {
    fixture::database(test).await.map_err(clean)
}

pub async fn database(test: impl AsyncFnOnce(Database) -> Result<()>) -> Result<()> {
    fixture::installed(async |pool| test(PgStore::open(pool).await?.into()).await).await
}

pub fn message(id: u128, route: usize, key: Option<&str>) -> Entry {
    let r = &registrations()[route];
    let id = Uuid::from_u128(id);
    Entry {
        meta: Meta {
            id,
            source: "test".into(),
            topic: r.topic,
            version: r.version,
            key: key.map(str::to_owned),
            seq: None,
            time: UNIX_EPOCH,
            correlation_id: id,
            causation_id: None,
            attempt: 1,
        },
        kind: r.kind,
        message_type: None,
        queue: None,
        history: None,
        target: None,
        visible_at: None,
        expires_at: None,
        body: b"{}".as_slice().into(),
    }
}

pub async fn send(store: &Database, request: &Submit) -> Result<Accepted> {
    write(
        || &store.pool,
        Policy::submit(Instant::now(), request),
        request,
        submit,
    )
    .await
}

pub async fn append(db: &mut PgConnection, messages: &[Entry]) -> Result<Vec<Stored>> {
    lock(db, messages, None).await?;
    append_locked(db, messages).await
}

// Wait for the other session to reach the expected lock before releasing the first.
pub async fn waiting(db: &mut PgConnection, class: i32) -> Result<()> {
    loop {
        let waiter: Option<(i64, bool)> = query_as(
            "SELECT w.classid::bigint, EXISTS (
                 SELECT FROM pg_locks t WHERE t.pid = w.pid AND t.locktype = 'advisory'
                 AND t.granted AND t.mode = 'ShareLock' AND t.classid::bigint = $1)
             FROM pg_locks w WHERE w.locktype = 'advisory' AND NOT w.granted
               AND w.database = (SELECT oid FROM pg_database WHERE datname = current_database())",
        )
        .bind(i64::from(TOPIC))
        .fetch_optional(&mut *db)
        .await?;
        if let Some((actual, has_topic)) = waiter {
            assert_eq!(actual, i64::from(class));
            if class == GROUP {
                assert!(has_topic);
            }

            return Ok(());
        }

        sleep(Duration::from_millis(2)).await;
    }
}

pub async fn race(
    mut tx: Transaction<'static, Postgres>,
    second: impl Future<Output = Result<Accepted>>,
    class: i32,
) -> Result<Accepted> {
    tokio::pin!(second);
    tokio::select! {
        result = &mut second => panic!("expected lock {class}, got {result:?}"),
        ready = waiting(&mut tx, class) => ready?,
    }

    tx.commit().await?;

    second.await
}

// The worker and admission tasks need every operation to produce a Send future.
pub async fn journal<F: Future<Output = Result<()>> + Send>(
    count: i64,
    test: impl FnOnce(Database) -> F,
) -> Result<()> {
    fixture::installed(async |pool| {
        raw_sql(
            "INSERT INTO kelson_message.groups(name) VALUES ('mail');
             INSERT INTO kelson_message.subscriptions VALUES (1, 'report', 1, 'event', true, 5000)",
        )
        .execute(&pool)
        .await?;
        query(
            "INSERT INTO kelson_message.messages
                (id, kind, source, topic, version, key, correlation_id,
                 created, appended, crc, body)
             SELECT lpad(to_hex(n), 32, '0')::uuid, 'event', 'app', 'report', 1,
                    CASE WHEN n <> 3 THEN 'k'::bytea END, gen_random_uuid(), 0, n * 1000, 0, ''
             FROM generate_series(1, $1::bigint) n ORDER BY n",
        )
        .bind(count)
        .execute(&pool)
        .await?;

        test(PgStore::open(pool).await?.into()).await
    })
    .await
}

pub fn route() -> Subscription {
    Subscription::new("mail", "report", 1)
}

pub fn id(n: u128) -> CommandId {
    CommandId::from_u128(n)
}

pub async fn heads(store: &Database) -> Result<Vec<i64>> {
    Ok(
        query_scalar("SELECT seq FROM kelson_message.deliveries WHERE head ORDER BY seq")
            .fetch_all(&store.pool)
            .await?,
    )
}

pub async fn check_head_count(db: &mut PgConnection, expected: i64) -> Result<()> {
    let heads: i64 = query_scalar("SELECT count(*) FROM kelson_message.deliveries WHERE head")
        .fetch_one(db)
        .await?;
    assert_eq!(heads, expected);

    Ok(())
}

// The tiny fixtures would otherwise favor sequential scans regardless of index eligibility.
pub async fn indexes(db: &mut PgConnection, sql: &'static str, names: &[&str]) -> Result<()> {
    raw_sql("SET LOCAL enable_seqscan = off; SET LOCAL enable_bitmapscan = off")
        .execute(&mut *db)
        .await?;
    let plan = raw_sql(AssertSqlSafe(format!("EXPLAIN (GENERIC_PLAN) {sql}")))
        .fetch_all(db)
        .await?
        .iter()
        .map(|r| r.get::<String, _>(0))
        .collect::<Vec<_>>()
        .join("\n");
    for name in names {
        assert!(plan.contains(name), "missing {name} in {plan}");
    }

    Ok(())
}

pub fn warnings(message: &'static str) -> (subscriber::DefaultGuard, impl Fn() -> usize) {
    count_warnings(move |event| format!("{event:?}").contains(message))
}

pub async fn timed<I: ?Sized, T>(
    db: &mut PgConnection,
    (time, input, op): &(&Time, &I, impl AsyncFn(&mut PgConnection, &I) -> Result<T>),
) -> Result<T> {
    inject(db, time).await?;
    op(db, input).await
}

// The same clock drives every statement, including the last lease check after append.
pub async fn inject(db: &mut PgConnection, time: &Time) -> Result<()> {
    query(
        "SELECT set_config('search_path','fixture,pg_catalog,pg_temp',true),
                  set_config('lock_timeout','100ms',true), set_config('fixture.seconds',$1,true)",
    )
    .bind(
        time.wall_time()
            .duration_since(UNIX_EPOCH)?
            .as_secs()
            .to_string(),
    )
    .execute(db)
    .await?;

    Ok(())
}
