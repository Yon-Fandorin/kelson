use std::num::NonZeroU64;

use tokio::time::Instant;

use super::*;
use crate::{
    postgres::{registration, tests::support::*, transaction::*},
    store::tests::registrations,
};

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn existing_precedes_capacity_and_checks_nullable_fingerprint() -> Result<()> {
    database(async |store| {
        registration::register(&store, Instant::now(), &registrations()).await?;
        let request = |id, fingerprint| Submit::New {
            messages: vec![message(id, 0, None)],
            once: Some(SubmissionKey {
                scope: "s".into(),
                key: "k".into(),
                fingerprint,
            }),
            max_outstanding: NonZeroU64::new(1),
        };

        let mut tx = begin(&store.pool).await?;
        submit(&mut tx, &request(1, None)).await?;
        let accepted = race(tx, send(&store, &request(2, None)), lock::SUBMISSION).await?;
        assert!(matches!(accepted, Accepted::Existing(id) if id == Uuid::from_u128(1)));

        let err = send(&store, &request(3, Some(vec![1]))).await.unwrap_err();
        assert_eq!(err.kind(), Kind::AlreadyExists);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn capacity_serializes_only_limited_commands() -> Result<()> {
    database(async |store| {
        registration::register(&store, Instant::now(), &registrations()).await?;
        let request = |id, max| Submit::New {
            messages: vec![message(id, 0, None)],
            once: None,
            max_outstanding: NonZeroU64::new(max),
        };

        let mut tx = begin(&store.pool).await?;
        submit(&mut tx, &request(1, 1)).await?;
        send(&store, &request(2, 0)).await?;

        let err = race(tx, send(&store, &request(3, 2)), lock::GROUP)
            .await
            .unwrap_err();
        assert_eq!(err.kind(), Kind::Unavailable);

        Ok(())
    })
    .await
}
