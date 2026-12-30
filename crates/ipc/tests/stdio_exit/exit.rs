//! Tests exit deadlines, pipe draining, reaping and exit status.

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::{error::Error, fs, io, path::Path, process::Stdio, time::Duration};

use kelson_ipc::{SpawnOptions, spawn};
#[cfg(unix)]
use rustix::process::Signal;
#[cfg(unix)]
use tokio::time::pause;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    runtime::Builder,
    task::spawn_blocking,
    time::{Instant, sleep, timeout},
};

use super::child::{SAVED, child, request_pid};

pub async fn let_the_child_save_before_it_exits(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("shutdown");
    let mut handle = spawn(child("--saving-child", &marker)?)?;
    request_pid(&mut handle).await?;

    let status = handle.shutdown().await?;
    assert!(status.success(), "{status}");
    assert_eq!(fs::read_to_string(marker)?, SAVED);

    Ok(())
}

pub async fn give_a_dropped_child_the_same_time(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("drop");
    let mut handle = spawn(child("--saving-child", &marker)?)?;
    request_pid(&mut handle).await?;

    drop(handle);
    wait_until_saved(&marker).await;

    Ok(())
}

pub async fn give_a_cancelled_shutdown_the_same_time(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("cancel");
    let mut handle = spawn(child("--saving-child", &marker)?)?;
    request_pid(&mut handle).await?;

    // The child takes longer than this to save.
    let cancelled = timeout(Duration::from_millis(10), handle.shutdown()).await;
    assert!(cancelled.is_err());
    wait_until_saved(&marker).await;

    Ok(())
}

async fn wait_until_saved(marker: &Path) {
    while fs::read_to_string(marker).unwrap_or_default() != SAVED {
        sleep(Duration::from_millis(10)).await;
    }
}

// Neither output fits in a pipe. The child can only finish if both are drained.
pub async fn drain_the_output_of_an_exiting_child(dir: &Path) -> Result<(), Box<dyn Error>> {
    let options = SpawnOptions::default().exit_timeout(Duration::from_secs(20));

    let marker = dir.join("chatty-shutdown");
    let mut command = child("--chatty-child", &marker)?;
    command.stderr(Stdio::piped());
    let status = options.clone().spawn(command)?.shutdown().await?;
    assert_eq!(status.code(), Some(7), "{status}");

    let marker = dir.join("chatty-drop");
    let mut command = child("--chatty-child", &marker)?;
    command.stderr(Stdio::piped());
    // The supervisor has not had a chance to run on this thread yet.
    drop(options.spawn(command)?);
    wait_until_saved(&marker).await;

    Ok(())
}

pub async fn wait_without_closing_the_pipes() -> Result<(), Box<dyn Error>> {
    let mut handle = spawn(child("--failing-child", Path::new(""))?)?;
    assert!(
        timeout(Duration::from_millis(10), handle.wait())
            .await
            .is_err()
    );

    request_pid(&mut handle).await?;
    let (reader, writer) = handle.io()?;
    writer.write_u8(2).await?;
    writer.flush().await?;
    assert!(
        reader
            .read_u8()
            .await
            .is_err_and(|error| error.kind() == io::ErrorKind::UnexpectedEof)
    );

    let status = handle.wait().await?;
    assert_eq!(status.code(), Some(3));
    assert_eq!(handle.wait().await?, status);
    assert_eq!(handle.shutdown().await?, status);

    Ok(())
}

pub async fn wait_before_taking_stderr() -> Result<(), Box<dyn Error>> {
    let mut command = child("--early-exit", Path::new(""))?;
    command.stderr(Stdio::piped());
    let mut handle = spawn(command)?;
    let status = handle.wait().await?;
    assert_eq!(status.code(), Some(9));

    let mut stderr = handle.take_stderr().ok_or("missing stderr")?;
    let mut diagnostic = String::new();
    stderr.read_to_string(&mut diagnostic).await?;
    assert_eq!(diagnostic, "diagnostic");
    assert_eq!(handle.shutdown().await?, status);

    Ok(())
}

// A runtime without a time driver panics on any timer.
pub async fn need_the_time_driver_only_above_zero() -> Result<(), Box<dyn Error>> {
    let command = child("--stubborn-child", Path::new(""))?;
    let status = spawn_blocking(move || {
        let runtime = Builder::new_current_thread().enable_io().build()?;

        runtime.block_on(async {
            let mut handle = SpawnOptions::default()
                .exit_timeout(Duration::ZERO)
                .spawn(command)?;
            request_pid(&mut handle).await?;

            handle.shutdown().await
        })
    })
    .await??;

    assert!(!status.success(), "{status}");
    #[cfg(unix)]
    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()), "{status}");

    // A limit above zero needs the driver, and spawning panics without it.
    let spawned = spawn_blocking(|| {
        let runtime = Builder::new_current_thread().enable_io().build()?;

        // The program does not exist, so no process starts even if the check is lost.
        runtime
            .block_on(async { spawn(Command::new("kelson-no-such-program")) })
            .map(drop)
    })
    .await;
    assert!(
        spawned.as_ref().is_err_and(|error| error.is_panic()),
        "{spawned:?}"
    );

    Ok(())
}

// `sleep` handles no signal, so its status names the first one that reaches it.
#[cfg(unix)]
pub async fn send_no_sigterm_at_zero() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new("sleep");
    command.arg("30");
    let handle = SpawnOptions::default()
        .exit_timeout(Duration::ZERO)
        .spawn(command)?;

    let status = handle.shutdown().await?;

    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()), "{status}");

    Ok(())
}

#[cfg(unix)]
pub async fn terminate_a_child_that_ignores_stdin(dir: &Path) -> Result<(), Box<dyn Error>> {
    let marker = dir.join("terminate");
    // The child needs only a moment after SIGTERM, and this leaves it plenty.
    let mut handle = SpawnOptions::default()
        .exit_timeout(Duration::from_secs(2))
        .spawn(child("--terminating-child", &marker)?)?;
    request_pid(&mut handle).await?;

    let status = handle.shutdown().await?;

    assert_eq!(status.code(), Some(5), "{status}");
    assert_eq!(fs::read_to_string(marker)?, SAVED);

    Ok(())
}

#[cfg(unix)]
pub async fn terminate_a_child_that_never_stops_writing() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new("sh");
    command.args(["-c", "read line; exec yes"]);
    let handle = SpawnOptions::default()
        .exit_timeout(Duration::from_millis(200))
        .spawn(command)?;

    // Reading the endless output must not hold up the waits.
    let status = handle.shutdown().await?;

    assert_eq!(status.signal(), Some(Signal::TERM.as_raw()), "{status}");

    Ok(())
}

pub async fn kill_a_child_that_ignores_every_request_to_exit() -> Result<(), Box<dyn Error>> {
    let mut handle = spawn(child("--stubborn-child", Path::new(""))?)?;
    request_pid(&mut handle).await?;

    // A paused clock jumps to the next timer, so Unix does not spend the waits in real time.
    // Windows reads the child's stdout on a blocking thread, and the clock cannot jump while that
    // read is pending, so Windows keeps the real clock.
    #[cfg(unix)]
    pause();
    let started = Instant::now();
    let status = handle.shutdown().await?;
    let waited = started.elapsed();

    // The handle waits the default 3 seconds, and once more after SIGTERM on Unix. The slack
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
