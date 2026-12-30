use std::{
    env,
    panic::{AssertUnwindSafe, resume_unwind},
    time::Duration,
};

use futures_util::FutureExt;
use kelson_message::{
    PgStore, Result,
    sqlx::{AssertSqlSafe, PgPool, postgres::PgPoolOptions, query},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

// Identifiers in dynamic DDL come only from the random database name.
pub async fn database(test: impl AsyncFnOnce(PgPool) -> Result<()>) -> Result<()> {
    let url = env::var("KELSON_POSTGRES_URL").expect("run check-postgres.sh");
    let admin = PgPool::connect(&url).await?;
    let name = format!("kelson_{:016x}", getrandom::u64().unwrap());
    query(AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&admin)
        .await?;
    let pool = PgPool::connect_lazy_with((*admin.connect_options()).clone().database(&name));
    // Fault tests may advance the Tokio clock by 30 seconds.
    let result = AssertUnwindSafe(timeout(Duration::from_secs(60), test(pool)))
        .catch_unwind()
        .await;
    query(AssertSqlSafe(format!("DROP DATABASE {name} WITH (FORCE)")))
        .execute(&admin)
        .await?;
    query(AssertSqlSafe(format!("DROP ROLE IF EXISTS {name}")))
        .execute(&admin)
        .await?;
    result.unwrap_or_else(|e| resume_unwind(e))?
}

pub async fn installed(test: impl AsyncFnOnce(PgPool) -> Result<()>) -> Result<()> {
    database(async |pool| {
        PgStore::migrate(&pool).await?;
        test(pool).await
    })
    .await
}

pub fn single(pool: &PgPool) -> PgPool {
    PgPoolOptions::new()
        .max_connections(1)
        .connect_lazy_with((*pool.connect_options()).clone())
}

// Stop at the simple COMMIT query, either before sending it or after losing its reply.
pub async fn relay_commit(
    client: &mut TcpStream,
    server: &mut TcpStream,
    forward: bool,
) -> Result<()> {
    let (mut request, mut reply) = ([0; 4096], [0; 4096]);
    loop {
        tokio::select! {
            n = server.read(&mut reply) => {
                let n = n?;
                assert_ne!(n, 0);
                client.write_all(&reply[..n]).await?;
            },
            n = client.read(&mut request) => {
                let mut n = n?;
                assert_ne!(n, 0);
                if request[0] == b'Q' && n < 12 {
                    client.read_exact(&mut request[n..12]).await?;
                    n = 12;
                }

                if &request[..n] == b"Q\0\0\0\x0bCOMMIT\0" {
                    if forward {
                        server.write_all(&request[..n]).await?;
                        server.read_exact(&mut reply[..12]).await?;
                        assert_eq!(&reply[..12], b"C\0\0\0\x0bCOMMIT\0");
                    }

                    return Ok(());
                }

                server.write_all(&request[..n]).await?;
            }
        }
    }
}
