//! Installing and opening a PostgreSQL journal.

use kelson_message::{
    Kind, PgStore, Result,
    sqlx::{AssertSqlSafe, PgPool, query},
};
use tokio::task::yield_now;

use crate::fixture;

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn newer_format() -> Result<()> {
    fixture::database(async |pool| {
        PgStore::migrate(&pool).await?;
        query("UPDATE kelson_message.journal SET format = 2")
            .execute(&pool)
            .await?;
        PgStore::open(pool.clone()).await?;

        query("UPDATE kelson_message.journal SET min_reader = 2")
            .execute(&pool)
            .await?;
        let error = PgStore::open(pool.clone()).await.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(error.to_string().contains("upgrade"));
        assert!(PgStore::migrate(&pool).await.is_err());

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn read_only() -> Result<()> {
    fixture::database(async |pool| {
        PgStore::migrate(&pool).await?;
        let options = (*pool.connect_options())
            .clone()
            .options([("default_transaction_read_only", "on")]);
        let error = PgStore::open(PgPool::connect_lazy_with(options))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(error.to_string().contains("writable"));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn deployment_needs_create_on_the_database() -> Result<()> {
    fixture::database(async |pool| {
        let options = pool.connect_options();
        let name = options.get_database().unwrap();
        query(AssertSqlSafe(format!("CREATE ROLE {name}")))
            .execute(&pool)
            .await?;
        let app = PgPool::connect_lazy_with((*options).clone().options([("role", name)]));
        let error = PgStore::migrate(&app).await.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(error.to_string().contains("CREATE on the database"));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn rejects_two_different_journals() -> Result<()> {
    fixture::database(async |pool| {
        PgStore::migrate(&pool).await?;
        fixture::database(async |other| {
            PgStore::migrate(&other).await?;
            while pool.num_idle() == 0 {
                yield_now().await;
            }

            pool.set_connect_options((*other.connect_options()).clone());

            let error = PgStore::open(pool).await.unwrap_err();
            assert!(error.to_string().contains("same journal"));

            Ok(())
        })
        .await
    })
    .await
}
