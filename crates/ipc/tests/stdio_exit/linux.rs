//! Observes process lifetime independently of pipe EOF.

use std::{
    error::Error,
    fs::{self, OpenOptions},
    io::{self, Write},
    panic::resume_unwind,
    path::Path,
    time::Duration,
};

use kelson_ipc::{SpawnOptions, spawn};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    runtime::Builder,
    task::spawn_blocking,
    time::{sleep, timeout},
};

use super::child::{child, request_pid};

pub async fn reap_child_with_open_stdout() -> Result<(), Box<dyn Error>> {
    let mut handle = spawn(child("--failing-child", Path::new(""))?)?;
    let pid = request_pid(&mut handle).await?;
    let child_dir = Path::new("/proc").join(pid.to_string());
    let mut stdout = OpenOptions::new()
        .write(true)
        .open(child_dir.join("fd/1"))?;
    let (reader, writer) = handle.io()?;
    writer.write_u8(2).await?;
    writer.flush().await?;

    // No one polls wait or reads stdout while the supervisor reaps the child.
    timeout(Duration::from_secs(5), async {
        while child_dir.try_exists()? {
            sleep(Duration::from_millis(10)).await;
        }

        Ok::<(), io::Error>(())
    })
    .await
    .map_err(|_| "direct child was not reaped")??;

    stdout.write_all(b"tail")?;
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes).await?;
    assert_eq!(&bytes, b"tail");
    assert_eq!(handle.shutdown().await?.code(), Some(3));
    drop(stdout);

    Ok(())
}

pub async fn kill_the_child_with_its_runtime() -> Result<(), Box<dyn Error>> {
    let command = child("--stubborn-child", Path::new(""))?;
    let pid = spawn_blocking(move || {
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let (handle, pid) = runtime.block_on(async {
            let mut handle = spawn(command)?;
            let pid = request_pid(&mut handle).await?;

            io::Result::Ok((handle, pid))
        })?;

        // The supervisor cannot run again on this thread.
        drop(handle);
        drop(runtime);

        io::Result::Ok(pid)
    })
    .await??;

    wait_until_stopped(pid).await
}

pub async fn skip_the_grace_period_on_unwind() -> Result<(), Box<dyn Error>> {
    let mut handle = SpawnOptions::default()
        .exit_timeout(Duration::from_secs(20))
        .spawn(child("--stubborn-child", Path::new(""))?)?;
    let pid = request_pid(&mut handle).await?;

    let worker = tokio::spawn(async move {
        if let Ok(_pipes) = handle.io() {
            resume_unwind(Box::new("the worker panicked while borrowing the pipes"));
        }
    });
    assert!(worker.await.is_err_and(|error| error.is_panic()));

    wait_until_stopped(pid).await
}

// A killed process may stay a zombie until it is reaped.
async fn wait_until_stopped(pid: u32) -> Result<(), Box<dyn Error>> {
    timeout(Duration::from_secs(5), async {
        loop {
            match fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(error),
                Ok(stat)
                    if stat
                        .rsplit_once(") ")
                        .is_some_and(|(_, state)| state.starts_with('Z')) =>
                {
                    break;
                },
                Ok(_) => sleep(Duration::from_millis(10)).await,
            }
        }

        io::Result::Ok(())
    })
    .await
    .map_err(|_| "the child outlived its supervisor")??;

    Ok(())
}
