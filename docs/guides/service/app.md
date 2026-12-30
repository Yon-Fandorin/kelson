# Service lifecycle

[All guides](../README.md)

## Run a service

[Clone the repository](../README.md#run-the-repository-examples) and run all
`cargo run -p kelson` commands in this guide from its root.

Run `cargo run -p kelson --example service`. After `ready`,
press Ctrl+C once. The [example](../../../crates/kelson/examples/service.rs) logs
`admission closed`, finishes its work and exits. On Unix you can also send
SIGTERM to the binary. Windows also accepts Ctrl+Break.
A second OS notification during shutdown returns `RunError::Forced`. The example
then exits with code 130 and can lose pending work and telemetry.

Use `App::new("shop").run().await` to wait for shutdown or `run_with` for
one service task. Start once per process on a Tokio runtime with I/O and
time enabled. Signal registration can persist after startup errors.
An existing global subscriber prevents installation. A successful
installation remains in place after shutdown.

To send logs to a file or elsewhere as well, pass a `tracing-subscriber` layer
to `App::log_layer`. See [Add a layer](telemetry.md#add-a-layer).

The optional `kelson.toml` starts with these defaults for this example.

```toml
[app]
name = "shop"

[telemetry]
level = "info"
format = "pretty"

[lifecycle]
shutdown_delay = "0s"
shutdown_timeout = "30s"
```

To export telemetry, enable the `kelson/otlp` feature and set
`otlp = "http://localhost:4318"` in `[telemetry]`. The optional
`trace_sample_ratio` takes a number from 0 to 1 and requires an endpoint.
Set a fraction in `kelson.toml`, such as `trace_sample_ratio = 0.1`, or for one run with
`KELSON__TELEMETRY__TRACE_SAMPLE_RATIO=0.1`.
A build without this feature rejects an endpoint at startup.
To send a key with each export, add `[telemetry.otlp_headers]` as shown in
[collector address and headers](telemetry.md#collector-address-and-headers).
For a collector that takes gRPC, see
[send over gRPC](telemetry.md#send-over-grpc).
With the `otlp` feature, `cx.meter("shop")` returns a meter for your own metrics.
It returns `None` if `telemetry.otlp` is unset or telemetry shutdown has started.

Register a required section with `let app = app.config_section::<ShopConfig>("shop");`
and read it with `cx.config::<ShopConfig>()?` in the task. For a type without a
registered section, `config` returns an `UnregisteredConfig` error that names it.
Each name and type must be unique. [Configuration](config.md) uses the same
layering and validation rules as the standalone crate.
Unknown sections and keys that Serde skips produce warnings. The log
filter controls their output. The task can read them through `cx.warnings()`.

Run the [settings example](../../../crates/kelson/examples/settings.rs) with
`cargo run -p kelson --example settings`. It logs the order limit and exits.
Set `KELSON__SHOP__MAX_ORDERS=0` and run it again to see startup fail.

On shutdown, readiness turns off before the delay. The delay also applies
when the main task returns on its own or fails. Admission stays open
through the delay. Finish outstanding work when `cx.closed().await` returns
and join any tasks you started outside `cx.spawn`. If the task is still running at the deadline,
`cx.stopped()` wakes so that it can cancel its work. A context kept after the
run also wakes there after a clean shutdown.
The supervisor allows one second for cancellation and another second after
abort, then reports any unfinished task. Keep the runtime running and
await the result to observe shutdown errors. The ten-second limit for OTLP
shutdown starts when its blocking task starts. Set `App::shutdown_budget` to
limit the wait for a free thread in the blocking pool as well. After OTLP
shutdown, the app normally waits up to one more second for standard error.
Write the last logs before the service task returns.
A task that blocks the runtime can delay all these steps.

For the shutdown sequence and permit rules, see
[Shut down a service](lifecycle.md#shut-down-a-service).

## Run background tasks

Start a named task with `cx.spawn(name, future)` in `run_with` or either stage
of `run_prepared`. It can start while the app is still preparing. If preparation
fails or shutdown interrupts it, the app closes admission immediately and
collects the tasks together with preparation. They have one second to finish
before the app aborts them and reports an error. Otherwise they continue into
the service and share its drain deadline, grace periods and shutdown budget.

Returning `Ok(())` ends only the background task. Returning an error or
panicking logs the task name and failure and starts shutdown. The run reports
`RunError::Task` or `RunError::Join` and keeps earlier failures first. Returning
from the main task always starts shutdown. Once shutdown has been requested,
even after the run, `spawn` drops new futures without polling them and logs a
warning. Requests can still arrive during the shutdown delay, so do not rely on
`spawn` for work that a response has promised.

The [log](telemetry.md#configure-logging) of a failed background task includes
the sources of its error. Check what those sources print before returning an
error that contains user input.

For a loop, wait for `cx.closed()` alongside the next item so an idle task can
exit before the deadline. The [heartbeat example](../../../crates/kelson/README.md#background-tasks)
uses a cloned lifecycle handle for that signal.

### Serve HTTP and process jobs

Give the HTTP server and the message dispatcher the same lifecycle handle.
The worker then stops taking jobs when admission closes and finishes running
handlers. This example keeps jobs in memory, so jobs still queued at exit
are lost.

Outside the clone, run `cargo new --bin reports` and `cd reports`. Add these
dependencies under `[dependencies]` in `Cargo.toml` and replace `src/main.rs`
with the code below.

```toml
kelson = { version = "0.1", features = ["http"] }
kelson-message = "0.1"
serde = { version = "1", features = ["derive"] }
tokio = { version = "1", features = ["macros", "rt", "time"] }
```

```rust,ignore
use kelson::{
    App, RunError,
    http::{Http, axum::{Router, extract::State, http::StatusCode, routing::post}},
};
use kelson_message::{Command, Cx, Dispatcher, Handler};
use serde::{Deserialize, Serialize};

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build", key = month)]
struct BuildReport {
    month: u8,
}

struct Reports;

impl Handler<BuildReport> for Reports {
    async fn handle(&self, _cx: &mut Cx, job: BuildReport) -> kelson_message::Result<()> {
        println!("Building report for month {}", job.month);
        Ok(())
    }
}

async fn submit(State(jobs): State<Dispatcher>) -> kelson_message::Result<StatusCode> {
    jobs.send(BuildReport { month: 5 }).await?;
    Ok(StatusCode::ACCEPTED)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    App::new("shop")
        .run_with(|cx| async move {
            let mut jobs = Dispatcher::new("jobs");
            jobs.lifecycle(cx.lifecycle().clone())?;
            jobs.handle::<BuildReport>(Reports)?;
            let worker = jobs.worker().await?;
            cx.spawn("jobs", async move { worker.run().await });

            let routes = Router::new().route("/reports", post(submit)).with_state(jobs);
            let addr = "127.0.0.1:8080".parse()?;
            Http::new(routes).serve(addr, cx.lifecycle().clone()).await?;
            Ok(())
        })
        .await
}
```

Start the service with `cargo run`. In another terminal, run
`curl -i -X POST http://127.0.0.1:8080/reports`.
The response is `202 Accepted`. The worker prints the month. Press Ctrl+C to
stop both tasks.

## Name the settings files and variables

An `App` reads `kelson.toml` and `KELSON__` variables until you give them
another name.

```rust
let app = kelson::App::new("shop").configure(|config| config.name("shop"));
```

This app reads `shop.toml`, `shop.{profile}.toml`, `SHOP_PROFILE` and `SHOP__`
variables. The settings have a name of their own, so renaming the app does not
move them. [Configuration](config.md#choose-your-own-names-and-files) shows how
to read a file at another path.

## Configure a child process

Use the builder passed to `App::configure` to keep the defaults shown above.
This child ignores TOML files in its working directory and takes no settings
or substitutions from the process environment.

```rust
let app = kelson::App::new("child").configure(|config| {
    config
        .without_files()
        .without_environment()
        .override_value("telemetry.level", "warn")
});
app.run().await?;
```

Omit `without_environment` to keep environment variables and substitutions.
`${file:path}` references and OTLP's own process environment checks still apply.

Each `configure` call runs immediately and passes its result to the next call.
Returning a fresh `kelson::config::Config` discards previous inputs, including
the defaults for `app`, `telemetry` and `lifecycle`. Supply those sections
yourself if you replace the builder.

At startup, the app checks registrations, loads the inputs once and validates
each required section before installing telemetry. Inside `RunError::Startup`,
`StartupError::Registration` identifies invalid registrations,
`StartupError::Config` reports input errors such as an invalid log filter,
and `StartupError::Telemetry` covers installation failures such as an existing
subscriber.

## Bind a listener before readiness

Run `cargo run -p kelson --features http --example prepared_listener` to try the
[loopback listener](../../../crates/kelson/examples/prepared_listener.rs) without
a configuration file. Copy the logged `curl` command into another terminal.
The readiness probe returns HTTP 200. `curl` sends no `Origin` header, which
the [local access check](../auth/local.md#what-the-gate-checks) allows. Press
Ctrl+C to stop the service.

Use `App::run_prepared` when a bind failure must keep the service out of
`Ready`. The supervisor validates the configuration and installs telemetry
before calling `prepare`. Both tasks see the same settings and lifecycle.
During preparation there is no root permit and admission rejects all work.
Waiting for `cx.lifecycle().started()` inside `prepare` blocks startup because
the supervisor needs the preparation result before it can open admission.

Enable `kelson/http` and Tokio's `net`, `rt` and `macros` features. This example
registers its own `listen` section because it bypasses `App::http`. Set
`listen.http = "127.0.0.1:0"` in `kelson.toml` to let the OS choose the port.

```rust
use std::net::SocketAddr;

use kelson::{
    App, RunError,
    config::{serde::Deserialize, validator::Validate},
    http::{Http, axum::Router},
};
use tokio::net::TcpListener;

#[derive(Deserialize, Validate)]
#[serde(crate = "kelson::config::serde")]
#[validate(crate = "kelson::config::validator")]
struct Listen {
    http: SocketAddr,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    App::new("shop")
        .config_section::<Listen>("listen")
        .run_prepared(
            |cx| async move {
                let requested = cx.config::<Listen>()?.http;
                if !requested.ip().is_loopback() {
                    return Err("local HTTP requires a loopback address".into());
                }
                let listener = TcpListener::bind(requested).await?;
                let actual = listener.local_addr()?;
                Ok((listener, actual))
            },
            |cx, (listener, actual)| async move {
                println!("Listening on {actual}");
                Http::new(Router::new())
                    .local_only()
                    .serve_with_listener(listener, cx.lifecycle().clone())
                    .await?;
                Ok(())
            },
        )
        .await
}
```

`Http::serve_with_listener` uses the socket that preparation bound. It tries to
set `TCP_NODELAY` on each connection and uses the assigned port and peer
address for the [local access check](../auth/local.md). With `App::http`,
the service task binds after admission opens.

The supervisor decides whether to open admission under the same lock that
records shutdown requests. If it decides to open first, it publishes `Ready`,
takes the root permit and spawns the service task. If shutdown arrives before
the task's first poll and the total budget is already spent (for example,
with a zero budget), the supervisor can abort the task before it calls `run`.
The task then drops the prepared value.

Internal readiness can precede the first call to `accept`. If a parent process
needs to know when that call begins, have your listener notify it on entry
to `accept`. Waiting for a connection can deadlock if the parent waits for
the notification before connecting.

If shutdown wins during preparation, admission closes immediately without
the shutdown delay. Use `cx.closed()` to start cleanup. The supervisor keeps
the controller in `Draining` while it waits for preparation, so waiting for
`cx.stopped()` can stall cleanup. It allows one second for preparation to
finish and another second after abort. The total budget limits both waits.
The supervisor skips `run` and drops any value it receives. Make resources
safe to drop. After `RunError::Unreaped`, the socket may still be in use.

If you drop the `run_prepared` future without polling it, a panic from
dropping a callback's captured values can reach you. Once polling begins,
the app catches panics that unwind when it discards unused callbacks or a
prepared value outside the tasks. A shutdown request before the first poll
still yields `Ok(())` when you await the future.

If preparation fails or shutdown wins during preparation, the supervisor
also catches panics when it releases its reference to the settings. It keeps
earlier errors and continues telemetry cleanup within the remaining budget.
The app drops the panic payload separately to release any resources it owns.
If that drop also panics, the app leaves the second payload allocated.

The supervisor wraps errors from either callback in `RunError::Task`. A panic
in either task or an unexpected cancellation produces `RunError::Join`.
The supervisor ignores cancellation when it aborts preparation.

## Share a shutdown deadline with a CLI

Run `cargo run -p kelson --example shutdown` to try a
[programmatic shutdown](../../../crates/kelson/examples/shutdown.rs) without Ctrl+C.
The worker takes ownership of the batch permit and tells the caller it has
started. The caller requests shutdown. After admission closes, the worker
finishes the batch and releases the permit. The service joins the worker and
logs the total of 2500 cents before returning.

Get a `ShutdownHandle` before calling `run`, `run_with`, `run_prepared` or `http`.
A CLI stop command can call `request_shutdown()` synchronously. Await the run
future for the result. The request can return before admission closes.
Dropping a handle does nothing. Dropping a run future after its first poll
requests shutdown and leaves cleanup to the supervisor on the live runtime.

All handles share the first request time, even after the run ends. An OS
notification, a preparation failure or a service task exit can set it first.
Only OS notifications count toward `RunError::Forced`. If a request arrives
before the first poll, the run skips startup and returns `Ok(())`. After the app
finishes or is discarded, new requests have no effect.

Even after the first poll, `run_with` can return `Ok(())` without calling the
task if shutdown wins before admission opens. For a one-shot command, check
that the task signalled completion.

`request_shutdown()` reads the Tokio clock on the calling thread. It uses real
time outside a runtime or after Tokio's thread-local context has been destroyed.
If you pause or advance time in a test, pass the app's Tokio runtime handle
to the external thread. Keep the guard from
`let _entered = handle.enter();` alive while calling `request_shutdown()` so
`requested_at()` and the service use the same clock.

This CLI runs the service and listens for a stop command. It uses the same
ten seconds for service shutdown, CLI cleanup and runtime shutdown.

```rust
use std::{future::Future, time::Duration};

use kelson::{
    App, RunError,
    lifecycle::{Clock, SystemClock},
};
use tokio::runtime::Runtime;

fn run_cli(
    runtime: Runtime,
    stop_command: impl Future<Output = ()>,
    cleanup: impl Future<Output = ()>,
) -> Result<(), RunError> {
    let total = Duration::from_secs(10);
    let app = App::new("shop").shutdown_budget(total);
    let stop = app.shutdown_handle();
    let result = runtime.block_on(async {
        let run = app.run();
        tokio::pin!(run);
        tokio::select! {
            result = &mut run => result,
            () = stop_command => {
                stop.request_shutdown();
                run.await
            }
        }
    });

    if matches!(result, Err(RunError::Forced)) {
        runtime.shutdown_background();
        return result;
    }

    let deadline = stop.requested_at().and_then(|start| start.checked_add(total));
    let remaining = if let Some(end) = deadline {
        runtime.block_on(async {
            tokio::select! {
                biased;
                () = cleanup => end.saturating_duration_since(SystemClock.now()),
                () = tokio::task::coop::unconstrained(SystemClock.sleep_until(end)) => {
                    Duration::ZERO
                }
            }
        })
    } else {
        Duration::ZERO
    };
    runtime.shutdown_timeout(remaining);
    result
}
```

If the service uses six seconds, the CLI and runtime have four seconds left
between them. Read `SystemClock.now()` inside `block_on` after CLI cleanup so
the calculation uses the same Tokio clock as the service, even when time is
paused. The CLI polls cleanup first so completion wins a tie. Wrapping only
the timer in `unconstrained` lets it run even when cleanup uses up Tokio's
cooperative scheduling budget on every poll. Cleanup must still yield.

The example treats CLI cleanup as best effort. If the clock cannot
represent the deadline, the CLI stops waiting and keeps the service result.
Handle `RunError::Forced` immediately if the executable needs to exit on a
second notification.

The budget limits how long the supervisor waits. Validation, installation
and the standard error flush can continue after the caller returns. The
flush thread has one second of real time, including thread startup. The
supervisor skips the flush if the budget has already expired and stops
waiting if the app's clock reaches the deadline during the flush.

If the budget cuts short a wait for validation or installation, the supervisor
reports the error and continues cleanup. The caller still receives the error
if cleanup finishes before the next poll.

By default there is no total limit. The last `shutdown_budget` call wins.
Each wait keeps its own limit and stops sooner if the total budget runs out.
Zero collects results that are immediately available. Completion wins a tie.
The relative permit timeout still reports `RunError::TimedOut`. Cutting a wait
short reports `RunError::ShutdownDeadline` once. An unrepresentable deadline
reports `RunError::Clock`. When several failures occur, `RunError::Multiple`
holds them in a single vector in the order the supervisor observed them.

## Share a concurrency limit in `App`

Run `cargo run -p kelson --example limited` to try a
[shared limit](../../../crates/kelson/examples/limited.rs) of one export at a time.
The first export keeps its permit across both attempts by the second caller.
Look for `AtCapacity` before the shutdown request and `Inactive` after admission
closes. The example exits on its own.

Create the limit once with `cx.lifecycle().limited(max)` and share it
across callers. The drain also waits for the ordinary permit that `App`
acquires when it starts the service task. That permit uses no export slot.
See [Limit concurrent work](lifecycle.md#limit-concurrent-work) for the
rules on sharing slots and handling rejections.
