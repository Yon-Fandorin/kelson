//! Waits for startup, runs the service and shares one shutdown deadline with telemetry and stderr.

use std::sync::Arc;

use kelson_lifecycle::Lifecycle;
use tokio::sync::oneshot;
#[cfg(feature = "otlp")]
use tokio::task;

use super::{
    super::{context::Parts, error::RunError},
    budget::Budget,
    flush::flush_stderr,
    outcome::Outcome,
    plan::Service,
    service::{run_prepared_service, run_service},
    task::Tasks,
};
use crate::{settings::State, shutdown::Control, telemetry};

pub async fn serve(
    control: &Control,
    startup: impl Future<Output = Result<Option<(State, telemetry::Handle)>, RunError>>,
    plan: Option<Service>,
    report: oneshot::Sender<Outcome>,
) -> Outcome {
    tokio::pin!(startup);

    let (installed, startup_budget) = tokio::select! {
        biased;
        () = control.requested() => {
            let mut budget = Budget::new(control, Ok(()));
            let result = match budget.wait(&mut startup).await {
                Some(result) => result,
                None => {
                    // The caller can leave while we collect the blocking job
                    // and shut down any providers it installed.
                    let _ = report.send(budget.take_result());

                    startup.await
                },
            };

            (result, Some(budget))
        },
        result = &mut startup => (result, None),
    };

    // A request can arrive during the startup poll. In that case we
    // observe the startup result before calculating the deadline.
    let budget_with = |outcome| match startup_budget {
        Some(mut budget) => {
            budget.record(outcome);

            budget
        },
        None => Budget::new(control, outcome),
    };

    let (state, telemetry) = match installed {
        Ok(Some(installed)) => installed,
        Ok(None) => return budget_with(Ok(())).take_result(),
        Err(error) => return budget_with(Err(error)).take_result(),
    };

    #[cfg(feature = "otlp")]
    let otlp_enabled = state.otlp_enabled;
    for warning in &state.warnings {
        tracing::warn!(target: "kelson::app", %warning, "configuration warning");
    }

    // For an app without a worker, keep settings alive through telemetry shutdown
    // and output flushing.
    let retained_state;
    let mut budget = if control.handle.requested_at().is_some() {
        budget_with(Ok(()))
    } else {
        let mut lifecycle = Lifecycle::new();
        let (background, tasks) = Tasks::new();
        // The arm that keeps admission closed does not call this, so the settings stay here
        // until after telemetry shutdown.
        let parts_with = |state, handle| Parts {
            state,
            handle,
            stop: control.handle.clone(),
            background,
            #[cfg(feature = "otlp")]
            telemetry: telemetry.clone(),
        };

        match plan {
            Some(Service::Prepare(prepare)) => {
                let parts = parts_with(Arc::new(state), lifecycle.handle());

                run_prepared_service(lifecycle, parts, prepare, tasks, control).await
            },
            Some(Service::Run(worker)) if let Some(permit) = control.open(&mut lifecycle) => {
                let parts = parts_with(Arc::new(state), lifecycle.handle());

                run_service(lifecycle, parts, Some((worker, permit)), tasks, control).await
            },
            None if control.open(&mut lifecycle).is_some() => {
                retained_state = Arc::new(state);
                let parts = parts_with(retained_state.clone(), lifecycle.handle());

                run_service(lifecycle, parts, None, tasks, control).await
            },
            _ => {
                drop(lifecycle);

                // Leave the unused worker in `plan` until after telemetry shutdown.
                // Its destructor and the settings destructor can both panic.
                budget_with(Ok(()))
            },
        }
    };

    #[cfg(feature = "otlp")]
    if otlp_enabled {
        let handle = telemetry.clone();
        let flush = task::spawn_blocking(move || handle.shutdown());
        if let Some(result) = budget.wait(flush).await {
            budget.record(
                result
                    .map_err(RunError::Join)
                    .and_then(|result| result.map_err(RunError::Flush)),
            );
        }
    }

    flush_stderr(&mut budget, move |timeout| telemetry.flush_stderr(timeout)).await;
    #[cfg(test)]
    if let Some(after_flush) = control.after_flush {
        after_flush();
    }

    budget.take_result()
}

#[cfg(test)]
mod tests;
