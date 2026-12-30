//! Unix termination signals, forced exit and the standard error flush at the end of a run.

use std::{
    fs, future,
    ops::Range,
    path::Path,
    process,
    time::{Duration, Instant},
};

use kelson::{App, RunError, telemetry};
#[cfg(target_os = "linux")]
use tokio::time;
use tokio::{sync::oneshot, task};

use crate::{fixtures::SlowShop, probe::Probe};

#[test]
fn repeated_external_requests_do_not_count_as_os_notifications() {
    Probe::start("external-one").finish(0);
    Probe::start("external-two").finish(130);
}

#[test]
fn startup_cancellation_awaits_validation_without_opening_admission() {
    for case in ["starting", "starting-force"] {
        let mut probe = Probe::start(case);
        probe.wait_for("validating");
        probe.send_signal("-TERM");

        probe.wait_for("signalled");
        if case == "starting" {
            fs::write(probe.directory.path().join("resume"), []).unwrap();
            probe.finish(0);
        } else {
            // Use a different signal so two pending notifications cannot coalesce.
            probe.send_signal("-INT");
            probe.finish(130);
        }
    }
}

#[test]
fn termination_drains_times_out_or_forces_exit() {
    let no_wait = Some(("KELSON__LIFECYCLE__SHUTDOWN_TIMEOUT", "0s"));
    for (case, setting) in [
        (
            "drain",
            Some(("KELSON__LIFECYCLE__SHUTDOWN_DELAY", "500ms")),
        ),
        ("timeout", no_wait),
        ("force", None),
        ("abort", no_wait),
    ] {
        let mut probe = Probe::start_with(case, |command| {
            command.envs(setting);
        });
        probe.wait_for("ready");
        probe.send_signal("-TERM");
        probe.wait_for("closed");

        match case {
            "drain" => probe.wait_for("delaying"),
            "timeout" => probe.wait_for("cancelled"),
            "force" => probe.send_signal("-TERM"),
            "abort" => {},
            _ => unreachable!(),
        }

        probe.finish(if case == "force" { 130 } else { 0 });
    }
}

#[test]
fn a_blocked_standard_error_cannot_hold_up_shutdown() {
    for case in ["finish", "force"] {
        let mut probe = Probe::start_blocked(case);
        // Configuration warnings are logged before the service is ready.
        probe.wait_for("ready");
        if case == "force" {
            probe.send_signal("-TERM");
            probe.wait_for("closed");
            probe.send_signal("-INT");
        }

        probe.finish(if case == "force" { 130 } else { 0 });
    }
}

#[test]
fn a_second_signal_returns_immediately_after_the_controller_stops() {
    Probe::start_blocked("force-flush").finish(130);
}

#[test]
fn standard_error_waits_one_real_second_even_with_a_busy_blocking_pool() {
    const ACCEPTED_MILLIS: Range<u128> = 900..1900;

    for case in ["busy-pool", "busy-pool-paused"] {
        let mut probe = Probe::start_blocked(case);
        probe.finish(0);

        let elapsed = fs::read_to_string(probe.directory.path().join("elapsed")).unwrap();
        let millis = elapsed.parse::<u128>().unwrap();
        assert!(ACCEPTED_MILLIS.contains(&millis), "{case} took {millis} ms");
    }
}

pub async fn external_signals(force: bool) {
    use rustix::process::{Signal, getpid, kill_process};
    use tokio::signal::unix::{SignalKind, signal};

    let mut term = signal(SignalKind::terminate()).unwrap();
    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let result = app
        .run_with(move |cx| async move {
            stop.request_shutdown();
            let first = stop.requested_at().unwrap();
            stop.request_shutdown();
            cx.closed().await;
            kill_process(getpid(), Signal::TERM).unwrap();
            term.recv().await.unwrap();
            assert_eq!(stop.requested_at(), Some(first));
            if force {
                kill_process(getpid(), Signal::INT).unwrap();
                future::pending::<()>().await;
            }

            Ok(())
        })
        .await;

    if force && matches!(result, Err(RunError::Forced)) {
        process::exit(130);
    }

    result.unwrap();
}

pub async fn force_during_flush() -> ! {
    use rustix::process::{Signal, getpid, kill_process};

    // A forced return must beat the one-second wait for the stderr flush.
    const FORCE_LIMIT: Duration = Duration::from_millis(800);

    let (sent, mut interrupt) = oneshot::channel();
    let result = App::new("shop")
        .run_with(move |cx| async move {
            // Keeps the writer blocked on the full pipe, so the flush has to wait.
            tracing::info!("blocked output");
            kill_process(getpid(), Signal::TERM).unwrap();
            cx.closed().await;
            task::spawn(async move {
                cx.stopped().await;
                // Linux waits for the stderr flush thread to start. Other Unix
                // targets send the second signal after the controller stops
                // without waiting for that thread.
                #[cfg(target_os = "linux")]
                while !flush_thread_started() {
                    time::sleep(Duration::from_millis(1)).await;
                }

                kill_process(getpid(), Signal::INT).unwrap();
                sent.send(Instant::now()).unwrap();
            });

            Ok(())
        })
        .await;
    let returned = Instant::now();
    let elapsed = interrupt
        .try_recv()
        .map(|start| returned.duration_since(start));
    if matches!(result, Err(RunError::Forced))
        && matches!(elapsed, Ok(duration) if duration < FORCE_LIMIT)
    {
        process::exit(130);
    }

    panic!("forced exit returned {result:?} after {elapsed:?}");
}

#[cfg(target_os = "linux")]
fn flush_thread_started() -> bool {
    // Linux truncates the thread name "kelson-stderr-flush" to 15 bytes.
    fs::read_dir("/proc/self/task").unwrap().any(|entry| {
        fs::read_to_string(entry.unwrap().path().join("comm"))
            .is_ok_and(|name| name.starts_with("kelson-stderr-f"))
    })
}

// Finishes the service while a blocking task holds a pool thread, and
// records how long the run took after the service finished.
pub async fn busy_pool() {
    use std::sync::mpsc;

    // Keep the pool busy past the one-second stderr flush limit.
    const POOL_HOLD_TIMEOUT: Duration = Duration::from_secs(5);

    let (release, hold) = mpsc::channel::<()>();
    let (started, occupied) = oneshot::channel();
    let (finishing, start) = oneshot::channel();
    App::new("shop")
        .run_with(move |_| async move {
            task::spawn_blocking(move || {
                started.send(()).unwrap();
                let _ = hold.recv_timeout(POOL_HOLD_TIMEOUT);
            });
            occupied.await.unwrap();
            tracing::info!("service finished");
            finishing.send(Instant::now()).unwrap();

            Ok(())
        })
        .await
        .unwrap();
    let elapsed = start.await.unwrap().elapsed();
    drop(release);
    fs::write("elapsed", elapsed.as_millis().to_string()).unwrap();
}

// Receives a termination signal while startup validation still runs. With
// `force`, a second signal exits the probe.
pub async fn cancel_startup(force: bool) {
    use tokio::signal::unix::{SignalKind, signal};

    let mut first = signal(SignalKind::terminate()).unwrap();
    let run = App::new("shop")
        .config_section::<SlowShop>("shop")
        .run_with(|_| async { panic!("opened admission during startup cancellation") });
    let (result, ()) = tokio::join!(run, async {
        first.recv().await.unwrap();
        fs::write("signalled", []).unwrap();
    });

    if force && matches!(result, Err(RunError::Forced)) {
        process::exit(130);
    }

    // The parent releases validation only after the signal, so the run must wait for it.
    assert!(
        Path::new("resume").exists(),
        "returned before validation finished: {result:?}"
    );
    result.unwrap();
    telemetry::init(telemetry::Config::default()).unwrap();
}
