//! Runs both lanes until they are idle or the worker stops.

use std::{future::poll_fn, sync::Arc, task::Poll};

use tokio::task::coop;
use tokio_util::sync::CancellationToken;

#[cfg(feature = "postgres")]
use super::shutdown::Shutdown;
use super::{lane::Lane, schedule::Schedule, settings::Settings, slots::Capacity};
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use crate::journal::Backend;
use crate::{Delivery, Error, Kind, Queue, Result, memory::Memory, store::Store};

pub async fn drive(worker: &Settings, stop: Option<&CancellationToken>) -> Result<Vec<Delivery>> {
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    if let Some(journal) = &worker.dispatch.journal {
        return match journal {
            #[cfg(feature = "sqlite")]
            Backend::Sqlite(store) => drive_with(worker, Some(store), stop).await,
            #[cfg(feature = "postgres")]
            Backend::Postgres(pg) => drive_with(worker, Some(pg), stop).await,
        };
    }

    drive_with(worker, None::<&Arc<Memory>>, stop).await
}

pub async fn drive_with(
    worker: &Settings,
    journal: Option<&Arc<impl Store>>,
    stop: Option<&CancellationToken>,
) -> Result<Vec<Delivery>> {
    let driver = &worker.dispatch.driver;
    let _active = driver.active.try_lock().map_err(|_| {
        Error::from_kind(Kind::FailedPrecondition).context("the dispatcher is already running")
    })?;

    let mut memory = Lane::new(
        worker,
        &worker.dispatch.memory,
        Queue::Memory,
        &driver.memory,
    );
    let mut durable =
        journal.map(|store| Lane::new(worker, store, Queue::Journal, &driver.journal));

    let report = stop.is_none().then(Vec::new);
    let stop = stop.cloned().unwrap_or_default();
    let mut state = Schedule {
        journal: journal.map(Arc::as_ref),
        commits: 0,
        capacity: Capacity::new(&worker.dispatch.routes, worker.limit),
        turn: Queue::Memory,
        report,
        stop: &stop,
    };

    let stopped = async {
        match &worker.dispatch.lifecycle {
            Some(handle) => tokio::select! {
                () = handle.closed() => stop.cancel(),
                () = stop.cancelled() => {},
            },
            None => stop.cancelled().await,
        }
    };
    tokio::pin!(stopped);
    #[cfg(feature = "postgres")]
    let mut shutdown = None;

    loop {
        coop::consume_budget().await;
        let done = poll_fn(|cx| {
            if !state.closing() {
                let _ = stopped.as_mut().poll(cx);
            }

            // Poll both stores even when the first one progressed.
            let progress = match &mut durable {
                Some(other) if state.turn == Queue::Journal => {
                    other.step(cx, &mut state)? | memory.step(cx, &mut state)?
                },
                Some(other) => memory.step(cx, &mut state)? | other.step(cx, &mut state)?,
                None => memory.step(cx, &mut state)?,
            };

            #[cfg(feature = "postgres")]
            if state.closing()
                && let Some(Backend::Postgres(pg)) = &worker.dispatch.journal
                && let Some(lane) = &mut durable
            {
                let closing = shutdown.get_or_insert_with(|| Shutdown::new(pg));
                closing.step(cx, progress, &mut memory, lane);
            }

            if progress {
                Poll::Ready(Ok::<_, Error>(false))
            } else if (state.report.is_some() || state.closing())
                && memory.idle()
                && durable.as_ref().is_none_or(Lane::idle)
            {
                let rescan = !state.closing()
                    && (memory.stale(state.commits)
                        | durable
                            .as_mut()
                            .is_some_and(|lane| lane.stale(state.commits)));

                Poll::Ready(Ok(!rescan))
            } else {
                Poll::Pending
            }
        })
        .await?;
        if done {
            break;
        }
    }

    #[cfg(feature = "postgres")]
    if let Some(shutdown) = shutdown {
        shutdown.flush().await?;

        return Ok(state.report.unwrap_or_default());
    }

    if state.closing()
        && let Some(store) = journal
    {
        store.flush().await?;
    }

    Ok(state.report.unwrap_or_default())
}
