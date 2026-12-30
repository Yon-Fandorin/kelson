//! Tests exit deadlines, pipe draining, reaping and exit status.

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(target_os = "linux")]
use std::{env, fs::OpenOptions, io::Write, num::NonZeroUsize};
use std::{
    error::Error,
    fs, io,
    path::Path,
    process::{ExitStatus, Stdio},
    time::Duration,
};

use kelson_jsonrpc::{
    Connection, ConnectionError,
    ipc::{self, SpawnOptions},
};
#[cfg(target_os = "linux")]
use kelson_jsonrpc::{Incoming, Line};
#[cfg(unix)]
use rustix::process::Signal;
use serde_json::Value;
#[cfg(unix)]
use serde_json::json;
#[cfg(target_os = "linux")]
use tokio::sync::mpsc as signals;
#[cfg(unix)]
use tokio::{process::Command, time::pause};
use tokio::{
    runtime::Builder,
    task::spawn_blocking,
    time::{Instant, sleep, timeout},
};

use super::child::{SAVED, child};

pub async fn let_the_child_save_before_it_exits(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("shutdown");
    let client = Connection::from_child(ipc::spawn(child("--saving-child", &marker)?)?)?;
    client.call::<Value>("pid", ()).await?;

    let status = client.shutdown().await?.ok_or("missing status")?;

    assert!(status.success(), "{status}");
    assert_eq!(fs::read_to_string(marker)?, SAVED);

    Ok(())
}

pub async fn give_a_dropped_client_the_same_time(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("drop");
    let client = Connection::from_child(ipc::spawn(child("--saving-child", &marker)?)?)?;
    client.call::<Value>("pid", ()).await?;

    drop(client);
    wait_until_saved(&marker).await;

    Ok(())
}

pub async fn give_a_cancelled_shutdown_the_same_time(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("cancel");
    let client = Connection::from_child(ipc::spawn(child("--saving-child", &marker)?)?)?;
    client.call::<Value>("pid", ()).await?;

    // The child takes longer than this to save.
    let cancelled = timeout(Duration::from_millis(10), client.shutdown()).await;
    assert!(cancelled.is_err());
    wait_until_saved(&marker).await;

    Ok(())
}

pub async fn give_a_broken_connection_the_same_time(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("hangup");
    let client = Connection::from_child(ipc::spawn(child("--hangup-child", &marker)?)?)?;
    client.call::<Value>("pid", ()).await?;

    let broken = client.recv().await;
    assert!(
        matches!(broken, Err(ConnectionError::Frame(_))),
        "{broken:?}"
    );
    // The client is still alive, so the broken connection alone closed the child's stdin.
    wait_until_saved(&marker).await;

    let status = client.shutdown().await?.ok_or("missing status")?;
    assert!(status.success(), "{status}");

    Ok(())
}

// Each pipe holds less than the child writes while exiting, so it can finish only if the client
// reads both pipes to the end.
pub async fn drain_the_output_of_an_exiting_child(dir: &Path) -> Result<(), Box<dyn Error>> {
    // These clients close without waiting for a reply, so the exit timeout also has to cover the
    // child's start.
    let options = SpawnOptions::default().exit_timeout(Duration::from_secs(20));

    let marker = dir.join("chatty-shutdown");
    let mut command = child("--chatty-child", &marker)?;
    command.stderr(Stdio::piped());
    let status = Connection::from_child(options.clone().spawn(command)?)?
        .shutdown()
        .await?
        .ok_or("missing status")?;
    assert_eq!(status.code(), Some(7), "{status}");

    let marker = dir.join("chatty-drop");
    let mut command = child("--chatty-child", &marker)?;
    command.stderr(Stdio::piped());
    // On this single-threaded runtime the client drops before the driver gets its first poll.
    drop(Connection::from_child(options.spawn(command)?)?);
    wait_until_saved(&marker).await;

    Ok(())
}

pub async fn report_how_the_child_failed() -> Result<(), Box<dyn Error>> {
    let status = status_after_failing("--failing-child").await?;
    assert_eq!(status.code(), Some(3), "{status}");

    #[cfg(unix)]
    {
        let status = status_after_failing("--signaled-child").await?;
        assert_eq!(status.signal(), Some(Signal::USR1.as_raw()), "{status}");
    }

    Ok(())
}

// A runtime without a time driver panics on any timer.
pub async fn stop_without_a_time_driver_at_zero() -> Result<(), Box<dyn Error>> {
    let command = child("--stubborn-child", Path::new(""))?;
    let status = spawn_blocking(move || {
        let runtime = Builder::new_current_thread().enable_io().build()?;

        runtime.block_on(async {
            let client = Connection::from_child(
                SpawnOptions::default()
                    .exit_timeout(Duration::ZERO)
                    .spawn(command)?,
            )?;
            client
                .call::<Value>("pid", ())
                .await
                .map_err(io::Error::other)?;

            client.shutdown().await
        })
    })
    .await??
    .ok_or("missing status")?;

    assert!(!status.success(), "{status}");
    #[cfg(unix)]
    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()), "{status}");

    Ok(())
}

// `sleep` handles no signal, so its status names the first one that reaches it.
#[cfg(unix)]
pub async fn send_no_sigterm_at_zero() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new("sleep");
    command.arg("30");
    let client = Connection::from_child(
        SpawnOptions::default()
            .exit_timeout(Duration::ZERO)
            .spawn(command)?,
    )?;

    let status = client.shutdown().await?.ok_or("missing status")?;

    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()), "{status}");

    Ok(())
}

#[cfg(unix)]
pub async fn give_a_child_that_closed_stdout_the_same_time(
    dir: &Path,
) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("closed-stdout");
    let script = "read line; exec 1>&-; while read line; do :; done; sleep 0.2; \
                  printf saved > \"$0\"; exit 4";
    let mut command = Command::new("sh");
    command.args(["-c", script]).arg(&marker);
    let client = Connection::from_child(ipc::spawn(command)?)?;
    client.notify(&json!({"method": "close"})).await?;

    let closed = client.recv().await;
    assert!(matches!(closed, Err(ConnectionError::Closed)), "{closed:?}");
    wait_until_saved(&marker).await;

    let status = client.shutdown().await?.ok_or("missing status")?;
    assert_eq!(status.code(), Some(4), "{status}");

    Ok(())
}

#[cfg(unix)]
pub async fn terminate_a_child_that_ignores_stdin(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("terminate");
    // The child needs only a moment after SIGTERM, and this leaves it plenty.
    let client = Connection::from_child(
        SpawnOptions::default()
            .exit_timeout(Duration::from_secs(2))
            .spawn(child("--terminating-child", &marker)?)?,
    )?;
    client.call::<Value>("pid", ()).await?;

    let status = client.shutdown().await?.ok_or("missing status")?;

    assert_eq!(status.code(), Some(5), "{status}");
    assert_eq!(fs::read_to_string(marker)?, SAVED);

    Ok(())
}

#[cfg(unix)]
pub async fn terminate_a_child_that_never_stops_writing() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new("sh");
    command.args(["-c", "read line; exec yes"]);
    let client = Connection::from_child(
        SpawnOptions::default()
            .exit_timeout(Duration::from_millis(200))
            .spawn(command)?,
    )?;

    // Reading the endless output must not hold up the waits.
    let status = client.shutdown().await?.ok_or("missing status")?;

    assert_eq!(status.signal(), Some(Signal::TERM.as_raw()), "{status}");

    Ok(())
}

pub async fn kill_a_child_that_ignores_every_request_to_exit() -> Result<(), Box<dyn Error>> {
    let client = Connection::from_child(ipc::spawn(child("--stubborn-child", Path::new(""))?)?)?;
    client.call::<Value>("pid", ()).await?;

    // A paused clock jumps to the next timer, so Unix does not spend the waits in real time.
    // Windows reads the child's stdout on a blocking thread, and the clock cannot jump while that
    // read is pending, so Windows keeps the real clock.
    #[cfg(unix)]
    pause();
    let started = Instant::now();
    let status = client.shutdown().await?.ok_or("missing status")?;
    let waited = started.elapsed();

    // The client waits the default 3 seconds, and once more after SIGTERM on Unix. The slack
    // covers the kill and the reap on a real clock.
    let expected = Duration::from_secs(if cfg!(unix) { 6 } else { 3 });
    assert!(
        waited >= expected && waited < expected + Duration::from_secs(2),
        "{waited:?}"
    );
    assert!(!status.success(), "{status}");
    #[cfg(unix)]
    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()), "{status}");

    Ok(())
}

#[cfg(target_os = "linux")]
pub async fn reap_child_with_open_stdout() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--exiting-child");
    let (seen, mut lines) = signals::unbounded_channel();
    let client = Connection::builder()
        .wait_when_full()
        .receive_buffer_capacity(NonZeroUsize::MIN)
        .inspect_lines(move |line| {
            if let Line::Received(_) = line {
                let _ = seen.send(());
            }
        })
        .build_from_child(ipc::spawn(command)?)?;

    let pid = client
        .call::<Value>("pid", ())
        .await?
        .as_u64()
        .ok_or("missing PID")?;
    let child_dir = Path::new("/proc").join(pid.to_string());
    let mut stdout = OpenOptions::new()
        .write(true)
        .open(child_dir.join("fd/1"))?;

    assert_eq!(
        client.call::<Value>("finish", ()).await?,
        json!("final response")
    );
    // Two replies and two notifications have arrived. Exit while the second notification
    // still waits for room and the extra handle keeps stdout open.
    for _ in 0..4 {
        lines.recv().await.ok_or("missing line")?;
    }

    client.notify(&json!({"method": "exit"})).await?;
    timeout(Duration::from_secs(5), async {
        while child_dir.try_exists()? {
            sleep(Duration::from_millis(10)).await;
        }

        Ok::<(), io::Error>(())
    })
    .await
    .map_err(|_| "direct child was not reaped after the final response")??;

    let waited = client.wait_child().await?.ok_or("missing status")?;
    assert!(waited.success(), "{waited}");
    stdout.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"tail\"}\n")?;
    for expected in ["first", "last", "tail"] {
        assert!(matches!(
            client.recv().await?,
            Incoming::Notification { method, params: None } if method == expected
        ));
    }

    let status = client.shutdown().await?.ok_or("missing status")?;
    assert!(status.success(), "{status}");
    drop(stdout);

    Ok(())
}

#[cfg(target_os = "linux")]
pub async fn kill_the_child_with_its_runtime() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--child");
    // A blocking thread can own a second runtime and drop it.
    let pid = spawn_blocking(move || {
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let (client, pid) = runtime.block_on(async {
            let client = Connection::from_child(ipc::spawn(command)?)?;
            let pid = client
                .call::<Value>("pid", ())
                .await
                .map_err(io::Error::other)?;

            io::Result::Ok((client, pid))
        })?;

        // The supervising task never runs again, so only `kill_on_drop` can stop the child.
        drop(client);
        drop(runtime);

        io::Result::Ok(pid.as_u64())
    })
    .await??
    .ok_or("missing PID")?;

    timeout(Duration::from_secs(5), async {
        while is_running(pid) {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "the child outlived its dropped runtime")?;

    Ok(())
}

// A process that is gone has no stat file. A killed one stays a zombie until it is reaped.
#[cfg(target_os = "linux")]
fn is_running(pid: u64) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        !stat
            .rsplit_once(") ")
            .is_some_and(|(_, state)| state.starts_with('Z'))
    })
}

// Calls a child that fails instead of answering, and returns how it ended.
async fn status_after_failing(mode: &str) -> Result<ExitStatus, Box<dyn Error>> {
    let client = Connection::from_child(ipc::spawn(child(mode, Path::new(""))?)?)?;
    client.call::<Value>("pid", ()).await?;

    // A cancelled wait leaves stdin open for the next call.
    assert!(
        timeout(Duration::from_millis(50), client.wait_child())
            .await
            .is_err()
    );
    let (first, second, failed) = tokio::join!(
        client.wait_child(),
        client.wait_child(),
        client.call::<Value>("fail", ())
    );
    assert!(matches!(failed, Err(ConnectionError::Closed)), "{failed:?}");

    let status = client.wait_child().await?.ok_or("missing status")?;
    assert_eq!(first?, Some(status));
    assert_eq!(second?, Some(status));
    assert_eq!(client.shutdown().await?, Some(status));

    Ok(status)
}

async fn wait_until_saved(marker: &Path) {
    while fs::read_to_string(marker).unwrap_or_default() != SAVED {
        sleep(Duration::from_millis(10)).await;
    }
}
