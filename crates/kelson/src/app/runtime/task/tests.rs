use super::*;
use crate::shutdown::Control;

#[tokio::test]
async fn spawn_warns_if_the_queue_closes_before_the_send() {
    use std::{fs, io, sync::Arc};

    use kelson_lifecycle::Lifecycle;
    use kelson_telemetry::tracing_subscriber::fmt;
    use tempfile::NamedTempFile;

    use super::super::{
        fixture::{in_child_process, inputs},
        startup::install,
    };
    use crate::app::context::Parts;

    if !in_child_process() {
        return;
    }

    let log = NamedTempFile::new().unwrap();
    let layer = fmt::layer()
        .json()
        .with_writer(Arc::new(log.reopen().unwrap()));
    let mut inputs = inputs();
    inputs.layers.push(Box::new(layer));
    let control = Control::new();
    let installed = install(inputs, &control.handle).await.unwrap().unwrap();
    let (background, mut tasks) = Tasks::new();
    let lifecycle = Lifecycle::new();
    let context = Parts {
        state: Arc::new(installed.0),
        handle: lifecycle.handle(),
        stop: control.handle.clone(),
        background,
        #[cfg(feature = "otlp")]
        telemetry: installed.1,
    }
    .into_context();

    // Model the sender having already checked for shutdown when the receiver closes.
    tasks.close(context.lifecycle());
    context.spawn("late", async { Ok::<_, io::Error>(()) });

    let events = fs::read_to_string(log.path()).unwrap();
    assert!(
        events
            .lines()
            .any(|line| line.contains("late") && line.contains("dropped a background task")),
        "{events}"
    );
}

#[tokio::test(start_paused = true)]
async fn reaping_preparation_reports_unexpected_cancellation() {
    let control = Control::new();
    control.handle.request_shutdown();
    let mut budget = Budget::new(&control, Ok(()));
    let (_, mut tasks) = Tasks::new();
    let preparation = tasks.start(future::pending());
    tasks.running.abort_all();

    tasks.reap(&mut budget, Some(preparation)).await;
    let result = budget.take_result();
    let Err(RunError::Join(error)) = result else {
        panic!("expected a join error: {result:?}");
    };
    assert!(error.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn a_task_that_ignores_abort_is_unreaped_after_two_grace_periods() {
    use std::{sync::mpsc, time::Duration};

    use tokio::{sync::oneshot, time};

    let control = Control::new();
    let mut budget = Budget::new(&control, Ok(()));
    let (started, running) = oneshot::channel();
    let (release, hold) = mpsc::channel::<()>();
    // Aborting a running blocking task has no effect, like a task that never yields.
    let (_, mut tasks) = Tasks::new();
    tasks.running.spawn_blocking(move || {
        started.send(()).unwrap();
        let _ = hold.recv();

        Ok(None)
    });
    running.await.unwrap();

    let start = time::Instant::now();
    let reaping = tokio::spawn(async move {
        tasks.reap(&mut budget, None).await;
        budget.take_result()
    });
    // A running blocking task keeps paused time from advancing on its own.
    while !reaping.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(5), "still waiting");
        time::advance(Duration::from_millis(100)).await;
    }

    let elapsed = start.elapsed();
    let result = reaping.await.unwrap();
    drop(release);

    assert!(matches!(result, Err(RunError::Unreaped)), "{result:?}");
    // One second to finish on its own and one more after abort, in 100 ms steps.
    assert!(
        (Duration::from_secs(2)..Duration::from_millis(2500)).contains(&elapsed),
        "{elapsed:?}"
    );
}
