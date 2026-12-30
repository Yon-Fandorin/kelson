//! Checks how a transaction ID resolves an uncertain commit.

use std::time::Duration;

use sqlx::{PgPool, postgres::PgPoolOptions, query, query_scalar};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    time::{self, Instant, timeout},
};

use super::super::{Policy, write};
use crate::{
    Dispatcher, Error, PgStore, Result,
    dispatch::Dispatch,
    postgres::tests::{fixture, support::empty},
    store::Submit,
    tests::{Build, Ignore},
};

// Relay one connection until SQLx sends COMMIT. Confirmation connects directly.
async fn lose_commit(
    pool: &PgPool,
    policy: Policy,
    forward: bool,
    read_only: bool,
) -> Result<Result<u32>> {
    let options = pool.connect_options();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let single = PgPoolOptions::new().max_connections(1).connect_lazy_with(
        (*options)
            .clone()
            .hostaddr(address.ip())
            .port(address.port()),
    );

    let relay = async {
        let (mut client, _) = listener.accept().await?;
        single.set_connect_options((*options).clone().statement_cache_capacity(0));
        let mut server = TcpStream::connect((options.get_host(), options.get_port())).await?;
        fixture::relay_commit(&mut client, &mut server, forward).await?;
        let mut request = [0; 1];
        // Even a long worker operation gets the full commit timeout.
        time::pause();
        time::advance(Duration::from_secs(9)).await;
        time::resume();
        assert!(
            timeout(Duration::from_millis(50), client.read(&mut request))
                .await
                .is_err()
        );
        time::pause();
        time::advance(Duration::from_secs(1)).await;
        time::resume();
        assert_eq!(
            timeout(Duration::from_secs(1), client.read(&mut request)).await??,
            0
        );
        if !forward {
            // Keep the server socket open until PostgreSQL releases the orphaned transaction.
            let mut bytes = Vec::new();
            timeout(Duration::from_secs(2), server.read_to_end(&mut bytes)).await??;
            assert!(bytes.windows(5).any(|w| w == b"25P03"));
        }

        Ok::<_, Error>(())
    };

    let mut attempts = 0;
    let work = write(
        || &single,
        policy,
        &read_only,
        async |db, read| {
            attempts += 1;
            if policy.is_worker() && attempts == 1 && !forward {
                time::pause();
                time::advance(Duration::from_secs(22)).await;
                time::resume();
            }

            query("SET LOCAL idle_in_transaction_session_timeout = '500ms'")
                .execute(&mut *db)
                .await?;
            if !read {
                query("UPDATE kelson_message.journal SET swept = swept + 1")
                    .execute(db)
                    .await?;
            }

            Ok(attempts)
        },
    );

    let (_, result) = tokio::try_join!(relay, async { Ok::<_, Error>(work.await) })?;

    Ok(result)
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn missing_commit_or_reply() -> Result<()> {
    empty(async |pool| {
        PgStore::migrate(&pool).await?;
        let admit = || Policy::Admission(Instant::now(), None);
        assert_eq!(lose_commit(&pool, admit(), true, false).await??, 1);
        assert_eq!(
            lose_commit(&pool, Policy::Worker(None), false, false).await??,
            2
        );
        assert_eq!(lose_commit(&pool, admit(), false, true).await??, 1);

        let swept: i64 = query_scalar("SELECT swept FROM kelson_message.journal")
            .fetch_one(&pool)
            .await?;
        assert_eq!(swept, 2);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn only_worker_writes_retry_after_transaction_id_reuse() -> Result<()> {
    empty(async |pool| {
        PgStore::migrate(&pool).await?;
        let mut app = Dispatcher::new("test");
        app.handle::<Build>(Ignore)?;
        let message = Dispatch::of(&app).encode(Build { id: 1 }, None, Default::default())?;
        let new = Submit::New {
            messages: vec![message.clone()],
            once: None,
            max_outstanding: None,
        };

        let follow = Submit::FollowUp(vec![message]);

        // A committed update with no matching message looks like another writer reusing our XID.
        let new = Policy::submit(Instant::now(), &new);
        assert!(lose_commit(&pool, new, true, false).await?.is_err());

        let follow = Policy::submit(Instant::now(), &follow);
        assert_eq!(lose_commit(&pool, follow, true, false).await??, 2);

        Ok(())
    })
    .await
}
