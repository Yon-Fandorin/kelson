//! Checks writes in PostgreSQL transactions that the caller commits or rolls back.

use kelson_message::{
    Dispatcher, JobQuery, Kind, PgStore, Result, Status,
    sqlx::{query, query_scalar},
};

use crate::{
    fixture,
    reports::{Build, Built, Warm, reports},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn the_order_and_all_messages_share_the_outer_commit() -> Result<()> {
    fixture::installed(async |pool| {
        let mut app = reports(PgStore::open(pool.clone()).await?)?;
        let history = app.record_history()?;
        query("CREATE TABLE orders (id integer PRIMARY KEY)")
            .execute(&pool)
            .await?;
        for commit in [false, true] {
            let mut tx = pool.begin().await?;
            query("INSERT INTO orders VALUES (1)")
                .execute(&mut *tx)
                .await?;
            let id = app.send_in(&mut tx, Build { month: 1 }).await?;
            app.publish_in(&mut tx, Built(1)).await?;
            let mut cx = app.cx();
            let ids = cx.send_all([Build { month: 2 }, Build { month: 3 }])?;
            cx.publish(Built(2))?;
            cx.write_in(&mut tx).await?;
            assert_eq!(app.status(id).await?, None);
            assert!(app.jobs(JobQuery::new("mail")).await?.is_empty());
            if commit {
                tx.commit().await?;
            } else {
                tx.rollback().await?;
            }

            let orders: i64 = query_scalar("SELECT count(*) FROM orders")
                .fetch_one(&pool)
                .await?;
            assert_eq!(orders, i64::from(commit));
            for job in [id, ids[0], ids[1]] {
                assert_eq!(app.status(job).await?, commit.then_some(Status::Pending));
            }

            assert_eq!(
                app.jobs(JobQuery::new("mail")).await?.len(),
                if commit { 2 } else { 0 }
            );
            assert!(history.entries().is_empty());
        }

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_transaction_requires_the_same_journal_and_read_committed() -> Result<()> {
    fixture::installed(async |pool| {
        let app = reports(PgStore::open(pool.clone()).await?)?;
        fixture::installed(async |other| {
            let mut tx = other.begin().await?;
            let error = app.send_in(&mut tx, Build { month: 1 }).await.unwrap_err();
            assert_eq!(error.kind(), Kind::FailedPrecondition);
            tx.rollback().await?;

            Ok(())
        })
        .await?;
        let mut tx = pool
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ")
            .await?;
        let error = app.publish_in(&mut tx, Built(1)).await.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        tx.rollback().await?;

        let mut tx = pool.begin().await?;
        let memory = Dispatcher::new("memory");
        for error in [
            memory
                .send_in(&mut tx, Build { month: 1 })
                .await
                .unwrap_err(),
            memory.publish_in(&mut tx, Built(1)).await.unwrap_err(),
            memory.cx().write_in(&mut tx).await.unwrap_err(),
        ] {
            assert_eq!(error.kind(), Kind::FailedPrecondition);
        }

        let mut mixed = app.cx();
        let durable = mixed.send(Build { month: 4 })?;
        let volatile = mixed.send(Warm)?;
        assert_eq!(
            mixed.write_in(&mut tx).await.unwrap_err().kind(),
            Kind::FailedPrecondition
        );
        tx.commit().await?;
        assert_eq!(app.status(durable).await?, None);
        assert_eq!(app.status(volatile).await?, None);

        Ok(())
    })
    .await
}
