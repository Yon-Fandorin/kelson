//! Checks which descendants survive shutdown, drop and process group signals.

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::{error::Error, io, path::Path, process::Stdio, time::Duration};

use kelson_ipc::{Child, SpawnOptions};
#[cfg(unix)]
use rustix::process::Signal;
use tokio::{
    io::AsyncReadExt,
    process::{ChildStderr, Command},
    runtime::Builder,
    task::spawn_blocking,
    time::timeout,
};

use super::child::{SAVED, child, request_pid};

pub fn refuse_missing_group_command(dir: &Path) {
    let missing = Command::new(dir.join("no-such-program"));
    let result = SpawnOptions::default().process_group().spawn(missing);
    assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::NotFound));
}

pub async fn stop_only_the_child_by_default() -> Result<(), Box<dyn Error>> {
    let alive = tempfile::tempdir()?;
    let options = SpawnOptions::default().exit_timeout(Duration::ZERO);
    let (handle, stderr) = start_family(options, "--parent", alive.path()).await?;
    handle.shutdown().await?;

    // The grandchild can still write after its parent has been reaped.
    drop(alive);
    assert_eq!(read_until_exit(stderr).await?, SAVED);

    Ok(())
}

pub async fn stop_the_group_on_shutdown() -> Result<(), Box<dyn Error>> {
    let alive = tempfile::tempdir()?;
    let options = SpawnOptions::default()
        .process_group()
        .exit_timeout(Duration::from_millis(200));
    let (handle, stderr) = start_family(options, "--parent", alive.path()).await?;

    let status = handle.shutdown().await?;
    assert!(!status.success(), "{status}");
    #[cfg(unix)]
    assert_eq!(status.signal(), Some(Signal::TERM.as_raw()), "{status}");

    assert!(read_until_exit(stderr).await?.is_empty());

    Ok(())
}

pub async fn kill_the_group_on_drop() -> Result<(), Box<dyn Error>> {
    let alive = tempfile::tempdir()?;
    let options = SpawnOptions::default()
        .process_group()
        .exit_timeout(Duration::ZERO);
    let (handle, stderr) = start_family(options, "--parent", alive.path()).await?;

    drop(handle);
    assert!(read_until_exit(stderr).await?.is_empty());

    Ok(())
}

pub async fn kill_the_group_on_runtime_drop() -> Result<(), Box<dyn Error>> {
    let alive = tempfile::tempdir()?;
    let mut command = child("--parent", alive.path())?;
    // This pipe stays readable after the runtime that spawned the child is gone.
    let (reader, writer) = io::pipe()?;
    command.stderr(writer);

    let output = spawn_blocking(move || {
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let handle = runtime.block_on(async {
            let mut handle = SpawnOptions::default().process_group().spawn(command)?;
            request_pid(&mut handle).await?;

            Ok::<_, io::Error>(handle)
        })?;

        drop(runtime);
        drop(handle);

        io::read_to_string(reader)
    });

    let result = timeout(Duration::from_secs(5), output)
        .await
        .map_err(|_| "the grandchild kept stderr open after runtime shutdown")?;
    let stderr = result??;
    assert!(stderr.is_empty(), "{stderr}");

    Ok(())
}

#[cfg(unix)]
pub async fn kill_the_child_even_if_it_left_the_group() -> Result<(), Box<dyn Error>> {
    let alive = tempfile::tempdir()?;
    let options = SpawnOptions::default()
        .process_group()
        .exit_timeout(Duration::ZERO);
    let (handle, stderr) = start_family(options, "--moving-parent", alive.path()).await?;

    let status = timeout(Duration::from_secs(5), handle.shutdown())
        .await
        .map_err(|_| "the direct child survived the group kill")??;
    assert_eq!(status.signal(), Some(Signal::KILL.as_raw()), "{status}");
    assert!(read_until_exit(stderr).await?.is_empty());

    Ok(())
}

#[cfg(unix)]
pub async fn return_the_status_while_a_descendant_holds_stdout() -> Result<(), Box<dyn Error>> {
    let alive = tempfile::tempdir()?;
    let options = SpawnOptions::default().process_group();
    let (handle, stderr) = start_family(options, "--exiting-parent", alive.path()).await?;
    let status = timeout(Duration::from_secs(5), handle.shutdown()).await??;

    assert_eq!(status.code(), Some(6), "{status}");

    // The supervisor must not signal a group after reaping its leader.
    drop(alive);
    assert_eq!(read_until_exit(stderr).await?, SAVED);

    Ok(())
}

#[cfg(windows)]
pub async fn close_the_job_when_the_direct_child_exits() -> Result<(), Box<dyn Error>> {
    let alive = tempfile::tempdir()?;
    let mut command = child("--exiting-parent", alive.path())?;
    command.stderr(Stdio::piped());
    let mut handle = SpawnOptions::default().process_group().spawn(command)?;
    let stderr = handle.take_stderr().ok_or("missing stderr")?;

    // The grandchild holds stderr and waits for input that the test never sends.
    let status = timeout(Duration::from_secs(5), handle.wait()).await??;
    assert_eq!(status.code(), Some(6));
    assert!(read_until_exit(stderr).await?.is_empty());
    assert_eq!(handle.shutdown().await?, status);

    Ok(())
}

async fn start_family(
    options: SpawnOptions,
    mode: &str,
    alive: &Path,
) -> Result<(Child, ChildStderr), Box<dyn Error>> {
    let mut command = child(mode, alive)?;
    command.stderr(Stdio::piped());
    let mut handle = options.spawn(command)?;
    let stderr = handle.take_stderr().ok_or("missing stderr")?;

    // The reply confirms that the family is ready for shutdown.
    request_pid(&mut handle).await?;

    Ok((handle, stderr))
}

// Both processes keep their inherited stderr open until they exit.
async fn read_until_exit(mut stderr: ChildStderr) -> Result<String, Box<dyn Error>> {
    let mut output = String::new();
    timeout(Duration::from_secs(5), stderr.read_to_string(&mut output))
        .await
        .map_err(|_| "grandchild still holds stderr")??;

    Ok(output)
}
