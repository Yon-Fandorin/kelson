//! Checks command routing and event versions through journal submissions.

use sqlx::query_scalar;
use tokio::time::Instant;

use crate::{
    Rejection, Result,
    postgres::{registration, tests::support::*},
    rejection,
    store::{Submit, tests::registrations},
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn versions_and_binary_keys_are_exact() -> Result<()> {
    database(async |store| {
        let (_guard, count) = warnings("some subscribers only handle other versions");
        let mut routes = registrations();
        routes[1].topic = "other-version";
        routes[2].topic = "other-version";
        routes[1].version = 2;
        registration::register(&store, Instant::now(), &routes).await?;

        let key = "\0".repeat(2048);
        let event = |id, key: &str| {
            let mut m = message(id, 1, Some(key));
            m.meta.topic = "other-version";
            Submit::FollowUp(vec![m])
        };

        send(&store, &event(1, &key)).await?;
        let keys: Vec<Vec<u8>> = query_scalar("SELECT key FROM kelson_message.deliveries")
            .fetch_all(&store.pool)
            .await?;
        assert_eq!(keys, [key.into_bytes()]);

        send(&store, &event(2, "other")).await?;
        assert_eq!(count(), 1);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn send_only_commands_need_one_matching_subscription() -> Result<()> {
    database(async |store| {
        let send_only = Submit::FollowUp(vec![message(1, 0, None)]);
        let err = send(&store, &send_only).await.unwrap_err();
        assert_eq!(rejection(&err), Some(Rejection::NoHandler));

        let [mut route, ..] = registrations();
        route.group = "custom".into();
        registration::register(&store, Instant::now(), &[route]).await?;

        send(&store, &send_only).await?;
        registration::register(&store, Instant::now(), &registrations()).await?;
        let err = send(&store, &Submit::FollowUp(vec![message(2, 0, None)]))
            .await
            .unwrap_err();
        assert_eq!(rejection(&err), Some(Rejection::NoHandler));

        assert!(err.to_string().contains("exactly one group"));

        let mut local = message(3, 0, None);
        local.target = Some("absent".into());
        let err = send(&store, &Submit::FollowUp(vec![local.clone()]))
            .await
            .unwrap_err();
        assert_eq!(rejection(&err), Some(Rejection::NoHandler));
        assert!(err.to_string().contains("absent"));

        local.target = Some(registrations()[0].group.clone());
        send(&store, &Submit::FollowUp(vec![local])).await?;

        let groups: Vec<String> = query_scalar(
            "SELECT name FROM kelson_message.deliveries
             JOIN kelson_message.groups ON id = grp ORDER BY seq",
        )
        .fetch_all(&store.pool)
        .await?;
        assert_eq!(groups, ["custom", "application"]);

        Ok(())
    })
    .await
}
