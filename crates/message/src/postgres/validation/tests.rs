//! Checks key and group limits before PostgreSQL looks up subscriptions.

use tokio::time::Instant;

use crate::{
    Kind, Result,
    postgres::{
        registration,
        tests::support::{database, message, send},
    },
    store::{Submit, tests::registrations},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn oversized_keys_and_invalid_group_names_are_rejected() -> Result<()> {
    database(async |store| {
        let key = "\0".repeat(2048) + "x";
        let request = Submit::FollowUp(vec![message(1, 1, Some(&key))]);
        let err = send(&store, &request).await.unwrap_err();
        assert_eq!(err.kind(), Kind::InvalidArgument);

        let mut routes = registrations();
        for group in ["x".repeat(1025), "a\0b".into()] {
            routes[0].group = group;
            let err = registration::register(&store, Instant::now(), &routes)
                .await
                .unwrap_err();
            assert_eq!(err.kind(), Kind::InvalidArgument);
        }

        Ok(())
    })
    .await
}
