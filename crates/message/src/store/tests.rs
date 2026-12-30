//! Each backend calls `check` with an empty store and a clock it can advance without sleeping.

use std::time::UNIX_EPOCH;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
use tracing::subscriber;

use super::*;

const GROUP: &str = "application";
const TOPIC: &str = "report.build";
const EVENT: &str = "report.ready";
const START: SystemTime = UNIX_EPOCH;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn dead_warnings() -> (subscriber::DefaultGuard, impl Fn() -> usize) {
    count_warnings(|event| {
        let meta = event.metadata();

        meta.target() == "kelson::message" && meta.name() == "kelson.delivery.dead"
    })
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub fn count_warnings(
    matches: impl Fn(&tracing::Event<'_>) -> bool + Send + Sync + 'static,
) -> (subscriber::DefaultGuard, impl Fn() -> usize) {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    use tracing_subscriber::{
        Layer,
        layer::{Context, SubscriberExt},
    };

    struct Warnings<F>(F, Arc<AtomicUsize>);

    impl<S, F> Layer<S> for Warnings<F>
    where
        S: tracing::Subscriber,
        F: Fn(&tracing::Event<'_>) -> bool + 'static,
    {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            if *event.metadata().level() == tracing::Level::WARN && (self.0)(event) {
                self.1.fetch_add(1, Relaxed);
            }
        }
    }

    let count = Arc::new(AtomicUsize::new(0));
    let guard = subscriber::set_default(
        tracing_subscriber::registry().with(Warnings(matches, count.clone())),
    );

    (guard, move || count.load(Relaxed))
}

pub fn registrations() -> [Registration; 3] {
    let event = |group: &str, ordering| Registration {
        kind: MessageKind::Event,
        group: group.into(),
        topic: EVENT,
        version: 1,
        ordering,
    };

    [
        Registration {
            kind: MessageKind::Command,
            group: GROUP.into(),
            topic: TOPIC,
            version: 1,
            ordering: Ordering::Key,
        },
        event("free", Ordering::None),
        event("keyed", Ordering::Key),
    ]
}

// Install these registrations and start the store's wall clock at START.
pub async fn check(store: &impl Store, advance: impl FnOnce(Duration)) -> Result<()> {
    subscribers_choose_their_own_ordering(store).await?;
    keys_serialize_only_their_own_deliveries(store).await?;
    release_preserves_the_attempt(store).await?;
    lost_results_have_no_effect_on_outputs_or_other_leases(store).await?;
    an_earlier_command_displaces_an_unclaimed_scheduled_head(store, advance).await
}

async fn subscribers_choose_their_own_ordering(store: &impl Store) -> Result<()> {
    let events = [10, 11].map(|number| {
        let mut event = command(number, "shared");
        event.meta.topic = EVENT;
        event.target = None;
        event.kind = MessageKind::Event;

        event
    });

    submit(store, Vec::from(events)).await?;

    let routes = || {
        registrations()
            .into_iter()
            .enumerate()
            .skip(1)
            .map(|(route, r)| Slots {
                route,
                kind: r.kind,
                group: r.group,
                topic: r.topic,
                version: r.version,
                available: 2,
            })
            .collect()
    };

    let mut limited = store.claim(routes(), 1).await?.claimed;
    assert_eq!(limited.len(), 1);
    let first = limited.pop().unwrap();
    assert_eq!(first.route, 1);
    store.release(first.lease);

    let batch = store.claim(routes(), usize::MAX).await?;
    assert_eq!(batch.claimed.len(), 3);
    for job in batch.claimed {
        if job.lease.group == "keyed" {
            assert_eq!(job.route, 2);
            assert_eq!(job.message.meta.id, id(10));
        }

        succeed(store, job.lease).await?;
    }

    let mut next = store.claim(routes(), usize::MAX).await?.claimed;
    assert_eq!(next.len(), 1);
    let job = next.pop().unwrap();
    assert_eq!(job.lease.group, "keyed");
    assert_eq!(job.message.meta.id, id(11));
    succeed(store, job.lease).await
}

async fn keys_serialize_only_their_own_deliveries(store: &impl Store) -> Result<()> {
    // Sequence order can differ from ID order even at the same wall time.
    let first = command(2, "a");
    let second = command(1, "a");
    let other = command(3, "b");
    submit(store, vec![first, second, other]).await?;

    let mut jobs = store.claim(slots(), usize::MAX).await?.claimed;
    jobs.sort_by_key(|job| job.message.meta.id);
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].message.meta.id, id(2));
    assert_eq!(jobs[1].message.meta.id, id(3));
    assert!(store.claim(slots(), usize::MAX).await?.claimed.is_empty());

    for job in jobs {
        succeed(store, job.lease).await?;
    }

    succeed(store, claim_one(store, 1).await?.lease).await
}

async fn release_preserves_the_attempt(store: &impl Store) -> Result<()> {
    submit(store, vec![command(4, "a")]).await?;
    let first = claim_one(store, 4).await?;
    store.release(first.lease.clone());

    // The run number still matches until the next claim, but the lease has ended.
    let late = Finish {
        lease: first.lease.clone(),
        block_key: false,
        outcome: Outcome::Succeeded(vec![]),
    };

    assert!(matches!(
        &store.finish(vec![late]).await?[..],
        [Commit::Lost]
    ));

    let next = claim_one(store, 4).await?;
    assert!(next.lease.run > first.lease.run);
    assert_eq!(next.message.meta.attempt, first.message.meta.attempt);
    assert_eq!(next.interruptions, first.interruptions);
    store.release(first.lease);
    succeed(store, next.lease).await
}

async fn lost_results_have_no_effect_on_outputs_or_other_leases(store: &impl Store) -> Result<()> {
    submit(store, vec![command(5, "a")]).await?;
    let lost = claim_one(store, 5).await?.lease;
    store.release(lost.clone());
    let live = claim_one(store, 5).await?.lease;
    let results = store
        .finish(vec![
            Finish {
                lease: lost,
                block_key: false,
                outcome: Outcome::Succeeded(vec![command(6, "b")]),
            },
            Finish {
                lease: live,
                block_key: false,
                outcome: Outcome::Succeeded(vec![command(7, "c")]),
            },
        ])
        .await?;

    let [
        Commit::Lost,
        Commit::Stored {
            status, outputs, ..
        },
    ] = &results[..]
    else {
        panic!("expected only the live lease to commit, got {results:?}");
    };

    assert_eq!(*status, Status::Succeeded);
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].id, id(7));
    succeed(store, claim_one(store, 7).await?.lease).await?;
    assert!(store.claim(slots(), usize::MAX).await?.claimed.is_empty());

    Ok(())
}

async fn an_earlier_command_displaces_an_unclaimed_scheduled_head(
    store: &impl Store,
    advance: impl FnOnce(Duration),
) -> Result<()> {
    let delay = Duration::from_secs(60);
    let at = START + delay;
    let mut scheduled = command(8, "a");
    scheduled.visible_at = Some(ReadyAt {
        wall: at,
        monotonic: None,
    });

    submit(store, vec![scheduled]).await?;
    submit(store, vec![command(9, "a")]).await?;

    succeed(store, claim_one(store, 9).await?.lease).await?;
    assert!(store.claim(slots(), usize::MAX).await?.claimed.is_empty());
    assert_eq!(store.next_ready(slots()).await?.unwrap().wall, at);

    let mut unseen = command(12, "unrequested");
    unseen.expires_at = Some(at);
    submit(store, vec![unseen]).await?;
    advance(delay);
    // The store expires every route, even when the worker requests none of them.
    assert!(store.claim(vec![], usize::MAX).await?.expired.is_empty());
    succeed(store, claim_one(store, 8).await?.lease).await
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
#[test]
fn format_one_message_checksum_is_stable() {
    use crate::journal::checksum;

    let mut message = command(1, "a");
    message.meta.correlation_id = id(2);
    message.meta.causation_id = Some(id(3));

    assert_eq!(
        checksum(&message, TOPIC, 4, 5, Some(6), None),
        4_003_781_504
    );
}

fn id(number: u128) -> Uuid {
    Uuid::from_u128(number)
}

fn command(number: u128, key: &str) -> Entry {
    Entry {
        meta: Meta {
            id: id(number),
            source: "local".into(),
            topic: TOPIC,
            version: 1,
            key: Some(key.into()),
            seq: None,
            time: START,
            correlation_id: id(number),
            causation_id: None,
            attempt: 1,
        },
        kind: MessageKind::Command,
        message_type: None,
        queue: None,
        history: None,
        target: Some(GROUP.into()),
        visible_at: None,
        expires_at: None,
        body: Arc::from(b"{}".as_slice()),
    }
}

fn slots() -> Vec<Slots> {
    vec![Slots {
        route: 0,
        kind: MessageKind::Command,
        group: GROUP.into(),
        topic: TOPIC,
        version: 1,
        available: 3,
    }]
}

async fn submit(store: &impl Store, messages: Vec<Entry>) -> Result<()> {
    let ids = messages.iter().map(|msg| msg.meta.id).collect::<Vec<_>>();
    let request = Submit::New {
        messages,
        once: None,
        max_outstanding: None,
    };

    let accepted = store.submit(request).await?;
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    let Accepted::Inserted(stored) = accepted else {
        panic!("expected new commands");
    };

    #[cfg(not(any(feature = "sqlite", feature = "postgres")))]
    let Accepted::Inserted(stored) = accepted;

    assert_eq!(stored.iter().map(|row| row.id).collect::<Vec<_>>(), ids);

    Ok(())
}

async fn claim_one(store: &impl Store, number: u128) -> Result<Claim> {
    let batch = store.claim(slots(), usize::MAX).await?;
    assert!(batch.expired.is_empty());
    assert_eq!(batch.claimed.len(), 1);

    let job = batch.claimed.into_iter().next().unwrap();
    assert_eq!(job.message.meta.id, id(number));
    assert_eq!(job.message.meta.seq, Some(job.lease.seq));
    assert_eq!(job.lease.group, GROUP);

    Ok(job)
}

async fn succeed(store: &impl Store, lease: Lease) -> Result<()> {
    let result = Finish {
        lease,
        block_key: false,
        outcome: Outcome::Succeeded(vec![]),
    };

    let commits = store.finish(vec![result]).await?;
    assert!(matches!(
        &commits[..],
        [Commit::Stored {
            status: Status::Succeeded,
            ..
        }]
    ));

    Ok(())
}
