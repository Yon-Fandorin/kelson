use sqlx::{AssertSqlSafe, PgPool, query, query_as, query_scalar, raw_sql};

use crate::{
    Kind, PgStore, Result,
    postgres::{
        tests::{fixture, support::empty},
        transaction::begin,
        write::{Policy, write},
    },
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn install_once() -> Result<()> {
    empty(async |pool| {
        let error = PgStore::open(pool.clone()).await.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(error.to_string().contains("PgStore::migrate"));

        write(
            || &pool,
            Policy::Install,
            &(),
            async |db, _| {
                assert_eq!(
                    query_scalar::<_, String>("SHOW lock_timeout")
                        .fetch_one(db)
                        .await?,
                    "0"
                );

                Ok(())
            },
        )
        .await?;

        raw_sql(
            "CREATE FUNCTION check_timeout() RETURNS event_trigger LANGUAGE plpgsql AS $$
                    BEGIN IF current_setting('lock_timeout') <> '5s' THEN
                        RAISE EXCEPTION 'missing migration timeout';
                    END IF; END $$;
                 CREATE EVENT TRIGGER check_timeout ON ddl_command_start
                    WHEN TAG IN ('CREATE SCHEMA')
                    EXECUTE FUNCTION check_timeout()",
        )
        .execute(&pool)
        .await?;

        tokio::try_join!(
            PgStore::migrate(&pool),
            PgStore::migrate(&pool),
            PgStore::migrate(&pool)
        )?;

        let id = PgStore::open(pool.clone()).await?.0.id;
        assert!(!id.is_nil());
        PgStore::migrate(&pool).await?;
        assert_eq!(PgStore::open(pool).await?.0.id, id);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn role_defaults_and_pool_limits() -> Result<()> {
    empty(async |pool| {
        let options = pool.connect_options();
        let name = options.get_database().unwrap();
        raw_sql(AssertSqlSafe(format!(
            "ALTER ROLE CURRENT_USER IN DATABASE {name}
                 SET default_transaction_isolation = 'serializable';
             ALTER DATABASE {name} SET search_path = public, pg_catalog;
             CREATE FUNCTION public.pg_current_xact_id_if_assigned() RETURNS xid8
                 LANGUAGE sql AS 'SELECT NULL::xid8';
             CREATE TABLE public.journal (id int)"
        )))
        .execute(&pool)
        .await?;

        let app = fixture::single(&pool);
        PgStore::migrate(&app).await?;
        let store = PgStore::open(app).await?;

        let settings = "SELECT current_setting('transaction_isolation'),
                               current_setting('search_path')";
        let mut held = store.0.pool.acquire().await?;
        let original: (String, String) = query_as(settings).fetch_one(&mut *held).await?;
        assert_eq!(
            original,
            ("serializable".into(), "public, pg_catalog".into())
        );

        assert_eq!(store.0.worker().options().get_max_connections(), 2);

        let mut tx = begin(store.0.worker()).await?;
        let limits: (String, String) = query_as(
            "SELECT current_setting('lock_timeout'),
                    current_setting('idle_in_transaction_session_timeout')",
        )
        .fetch_one(&mut *tx)
        .await?;
        assert_eq!(limits, ("5s".into(), "30s".into()));

        let actual: (String, String) = query_as(settings).fetch_one(&mut *tx).await?;
        assert_eq!(
            actual,
            ("read committed".into(), "pg_catalog, pg_temp".into())
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn operator_grants() -> Result<()> {
    empty(async |pool| {
        PgStore::migrate(&pool).await?;
        let options = pool.connect_options();
        let name = options.get_database().unwrap();
        raw_sql(AssertSqlSafe(format!(
            "CREATE ROLE {name};
             GRANT USAGE ON SCHEMA kelson_message TO {name};
             GRANT SELECT ON ALL TABLES IN SCHEMA kelson_message TO {name}"
        )))
        .execute(&pool)
        .await?;

        let app = PgPool::connect_lazy_with((*options).clone().options([("role", name)]));
        let error = PgStore::open(app.clone()).await.unwrap_err();
        assert_eq!(error.kind(), Kind::FailedPrecondition);
        assert!(error.to_string().contains("grant"));

        raw_sql(AssertSqlSafe(format!(
            "GRANT INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA kelson_message TO {name}"
        )))
        .execute(&pool)
        .await?;

        let store = PgStore::open(app).await?;
        write(
            || store.0.worker(),
            Policy::Worker(None),
            &(),
            async |db, _| {
                query("INSERT INTO kelson_message.groups (name) VALUES ('a')")
                    .execute(db)
                    .await?;

                Ok(())
            },
        )
        .await?;

        query("REVOKE EXECUTE ON FUNCTION pg_try_advisory_xact_lock(int,int) FROM PUBLIC")
            .execute(&pool)
            .await?;

        let error = PgStore::open(store.0.pool).await.unwrap_err();
        assert!(error.to_string().contains("EXECUTE"));

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn worker_refreshes_connection_options() -> Result<()> {
    empty(async |pool| {
        PgStore::migrate(&pool).await?;
        let store = PgStore::open(pool.clone()).await?;
        let _held = store.0.worker().acquire().await?;

        let mut first = true;
        write(
            || store.0.worker(),
            Policy::Worker(None),
            &(),
            async |db, _| {
                if first {
                    first = false;
                    pool.set_connect_options(
                        (*pool.connect_options())
                            .clone()
                            .application_name("rotated"),
                    );
                    query("DO $$ BEGIN RAISE SQLSTATE '25006'; END $$")
                        .execute(&mut *db)
                        .await?;
                }

                let name: String = query_scalar("SHOW application_name").fetch_one(db).await?;
                assert_eq!(name, "rotated");

                Ok(())
            },
        )
        .await
    })
    .await
}
