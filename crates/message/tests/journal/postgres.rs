//! Runs the shared journal scenarios against PostgreSQL.

use kelson_message::{PgStore, Result};

use crate::{
    fixture,
    scenarios::{cleanup, interrupted, replay, retained_key, retry_dead, shutdown},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn retained_key_and_mixed_queues() -> Result<()> {
    fixture::installed(async |pool| {
        retained_key(PgStore::open(pool.clone()).await?, async || {
            PgStore::open(pool.clone()).await
        })
        .await
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn retry_and_release() -> Result<()> {
    fixture::installed(async |pool| retry_dead(PgStore::open(pool).await?).await).await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn replay_and_removal() -> Result<()> {
    fixture::installed(async |pool| {
        replay(PgStore::open(pool.clone()).await?, async || {
            PgStore::open(pool.clone()).await
        })
        .await
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn cleanup_all_pages() -> Result<()> {
    fixture::installed(async |pool| cleanup(PgStore::open(pool).await?).await).await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn stopping_the_service_returns_an_interrupted_job_for_restart() -> Result<()> {
    fixture::installed(async |pool| {
        interrupted(PgStore::open(pool.clone()).await?, async || {
            PgStore::open(pool.clone()).await
        })
        .await
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn shutdown_releases_claims() -> Result<()> {
    fixture::installed(async |pool| {
        shutdown(PgStore::open(pool.clone()).await?, async || {
            PgStore::open(pool.clone()).await
        })
        .await
    })
    .await
}
