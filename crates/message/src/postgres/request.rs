//! Hands a change to the writer once, even when the transaction needs a retry.

use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;
use sqlx::PgConnection;
use tokio::sync::oneshot;

use super::{attached::Attached, transaction::bounded, write::Policy};
use crate::{Error, Kind, Result, journal::Call, store::Store};

pub type Operation<I, T> = for<'a> fn(&'a mut PgConnection, &'a I) -> BoxFuture<'a, Result<T>>;

struct Change<I, T> {
    input: I,
    operation: Operation<I, T>,
    call: Option<Arc<Call>>,
    take: Mutex<Option<oneshot::Sender<()>>>,
}

pub async fn send<I: Send + Sync + 'static, T: Send + 'static>(
    journal: &Attached,
    policy: Policy,
    call: Option<Call>,
    input: I,
    operation: Operation<I, T>,
    committed: impl FnOnce(&I, T) -> Result<T> + Send + 'static,
) -> Result<T> {
    let journal = journal.clone();
    let call = call.map(Arc::new);
    let (take, mut waiting) = oneshot::channel();
    let request = Change {
        input,
        operation,
        call: call.clone(),
        take: Mutex::new(Some(take)),
    };

    let writer = tokio::spawn(async move {
        if let Some(until) = policy.deadline() {
            bounded(until, journal.flush()).await?;
        } else {
            journal.flush().await?;
        }

        let value = journal
            .shared
            .write(|| &journal.store.pool, policy, &request, Change::apply)
            .await?;
        let receipt = committed(&request.input, value);
        journal.changed().notify_one();

        receipt
    });

    if let Some(call) = call {
        tokio::select! {
            biased;
            _ = &mut waiting => {},
            error = call.expired() => {
                // Closing and checking the channel resolves a simultaneous handoff.
                waiting.close();
                if waiting.try_recv().is_err() {
                    return Err(error);
                }
            }
        }
    }

    writer.await?
}

impl<I, T> Change<I, T> {
    async fn apply(db: &mut PgConnection, request: &Self) -> Result<T> {
        // Taking the request once covers all retries. A dropped receiver withdrew it.
        let take = request
            .take
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(take) = take {
            if let Some(error) = request.call.as_deref().and_then(Call::rejection) {
                return Err(error);
            }

            take.send(())
                .map_err(|()| Error::from_kind(Kind::Cancelled))?;
        }

        (request.operation)(db, &request.input).await
    }
}
