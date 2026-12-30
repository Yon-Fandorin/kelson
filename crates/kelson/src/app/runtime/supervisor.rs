//! Handles shutdown signals and chooses which result to report to the caller.

use kelson_lifecycle::Signals;
use scopeguard::ScopeGuard;
use tokio::sync::oneshot;

use super::{
    super::error::RunError,
    discard::discard,
    outcome::Outcome,
    plan::Service,
    serve::serve,
    startup::{Inputs, install},
};
use crate::shutdown::Control;

pub async fn start(control: Control, inputs: Inputs, plan: Option<Service>) -> Outcome {
    if control.handle.requested_at().is_some() {
        discard(plan);

        return Ok(());
    }

    let mut signals = Signals::listen().map_err(RunError::Signal)?;
    let stop = control.handle.clone();
    // Dropping the run future requests shutdown.
    let caller = scopeguard::guard(stop.clone(), |stop| stop.request_shutdown());
    let (force, forced) = oneshot::channel();
    let (report, early) = oneshot::channel();
    let supervisor = tokio::spawn(async move {
        let startup = install(inputs, &control.handle);
        let serving = serve(&control, startup, plan, report);
        tokio::pin!(serving);

        tokio::select! {
            biased;
            () = signals.next() => stop.request_shutdown(),
            result = &mut serving => return result,
        }

        tokio::select! {
            biased;
            () = signals.next() => {
                let _ = force.send(Err(RunError::Forced));
                let _ = serving.await;

                Err(RunError::Forced)
            },
            result = &mut serving => result,
        }
    });

    let completion = async { supervisor.await.map_err(RunError::Join)? };
    let result = prefer_report(forced, prefer_report(early, completion)).await;
    ScopeGuard::into_inner(caller);

    result
}

async fn prefer_report(
    mut report: oneshot::Receiver<Outcome>,
    fallback: impl Future<Output = Outcome>,
) -> Outcome {
    tokio::select! {
        biased;
        Ok(result) = &mut report => result,
        result = fallback => {
            // A report can arrive while polling the fallback. Close the
            // channel before checking so no later send can succeed.
            report.close();

            report.try_recv().unwrap_or(result)
        },
    }
}

#[cfg(test)]
mod tests;
