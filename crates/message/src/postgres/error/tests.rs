use sqlx::query;

use crate::{
    Kind, PgStore, Result,
    postgres::{
        tests::support::empty,
        write::{Policy, write},
    },
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn sql_errors_keep_kind_and_state_without_row_data() -> Result<()> {
    empty(async |pool| {
        PgStore::migrate(&pool).await?;
        let error = write(
            || &pool,
            Policy::Worker(None),
            &(),
            async |db, _| {
                query("INSERT INTO kelson_message.groups (name) VALUES ($1), ($1)")
                    .bind("private-payload")
                    .execute(db)
                    .await?;

                Ok(())
            },
        )
        .await
        .unwrap_err();
        assert_eq!(error.kind(), Kind::AlreadyExists);
        assert!(error.to_string().contains("SQLSTATE 23505"));
        assert!(
            !format!("{error:?} {error:#} {:?}", error.to_record()).contains("private-payload")
        );
        assert!(!error.is::<sqlx::Error>());

        Ok(())
    })
    .await
}
