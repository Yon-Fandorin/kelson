use std::time::Duration;

use sqlx::{PgConnection, query_scalar, raw_sql};
use tokio::{
    task::yield_now,
    time::{self, Instant},
};
use uuid::Uuid;

use crate::{
    MessageKind, PgStore, Result, Status,
    postgres::{
        attached::Attached,
        command::status,
        lock, registration,
        store::Database,
        tests::{fixture, support::message},
        write::Policy,
    },
    store::{self, Claim, Commit, Entry, Finish, Lease, Outcome, Slots, Store, Submit},
    tests::{APP, SECOND, Time},
};

pub async fn journal(test: impl AsyncFnOnce(Attached) -> Result<()>) -> Result<()> {
    fixture::installed(async |pool| {
        raw_sql(
            "CREATE SCHEMA fixture;
            CREATE FUNCTION fixture.clock_timestamp() RETURNS timestamptz LANGUAGE SQL VOLATILE
              AS $$ SELECT to_timestamp(current_setting('fixture.seconds')::double precision) $$;
            CREATE FUNCTION fixture.statement_timestamp() RETURNS timestamptz LANGUAGE SQL STABLE
              AS $$ SELECT fixture.clock_timestamp() $$",
        )
        .execute(&pool)
        .await?;
        let db = Database::from(PgStore::open(pool).await?);
        registration::register(&db, Instant::now(), &store::tests::registrations()).await?;
        let worker = Attached::new(db);
        worker.shared.clock.get_or_init(Time::default);

        test(worker).await
    })
    .await
}

pub fn command(id: u128, key: &str) -> Entry {
    Entry {
        target: Some(APP.into()),
        ..message(id, 0, Some(key))
    }
}

pub fn slots(available: usize) -> Vec<Slots> {
    vec![Slots {
        route: 0,
        kind: MessageKind::Command,
        group: APP.into(),
        topic: "report.build",
        version: 1,
        available,
    }]
}

pub fn done(lease: Lease) -> Finish {
    Finish {
        lease,
        block_key: false,
        outcome: Outcome::Succeeded(vec![]),
    }
}

impl Attached {
    pub fn advance(&self, seconds: u32) {
        self.shared.clock.get().unwrap().advance(SECOND * seconds);
    }

    pub async fn put(&self, messages: Vec<Entry>) -> Result<()> {
        self.submit(Submit::New {
            messages,
            once: None,
            max_outstanding: None,
        })
        .await?;

        Ok(())
    }

    pub async fn take(&self, n: u128) -> Result<Claim> {
        let mut batch = self.claim(slots(1), 1).await?;
        let job = batch.claimed.pop().unwrap();
        assert_eq!(job.message.meta.id, Uuid::from_u128(n));

        Ok(job)
    }

    pub async fn status(&self, n: u128) -> Result<Option<Status>> {
        self.shared
            .write(
                || &self.store.pool,
                Policy::Admission(Instant::now(), None),
                &n,
                async |db, n| status(db, Uuid::from_u128(*n)).await,
            )
            .await
    }

    pub async fn settle(&self, lease: Lease, outcome: Outcome) -> Result<Status> {
        let commits = self
            .finish(vec![Finish {
                lease,
                block_key: true,
                outcome,
            }])
            .await?;
        let [Commit::Stored { status, .. }] = commits[..] else {
            panic!("{commits:?}")
        };

        Ok(status)
    }
}

pub async fn two_waiters(db: &mut PgConnection) -> Result<()> {
    while !query_scalar::<_, bool>(
        "SELECT count(*)=2 FROM pg_locks WHERE locktype='advisory' AND NOT granted
           AND database=(SELECT oid FROM pg_database WHERE datname=current_database())",
    )
    .fetch_one(&mut *db)
    .await?
    {
        yield_now().await;
    }

    Ok(())
}

// Only a deferred batch can stay in the same lock queue past the initial 100 ms.
pub async fn retry_key(db: &mut PgConnection, previous: Option<i64>) -> Result<i64> {
    loop {
        if let Some(key) = query_scalar(
            "SELECT objid::bigint FROM pg_locks WHERE locktype='advisory' AND NOT granted
               AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
               AND classid::bigint=$2 AND objid::bigint IS DISTINCT FROM $1
               AND waitstart < clock_timestamp()-interval '200ms'",
        )
        .bind(previous)
        .bind(i64::from(lock::KEY))
        .fetch_optional(&mut *db)
        .await?
        {
            return Ok(key);
        }

        time::sleep(Duration::from_millis(10)).await;
    }
}
