//! Exercises stderr ownership before, during and after a byte exchange.

use std::{
    error::Error,
    fs::{self, File},
    io,
    path::Path,
    process::Stdio,
};

use kelson_ipc::spawn;
use tokio::io::{copy, sink};

use super::child::{OUTPUT_LEN, child, request_pid};

pub async fn refuse_to_use_an_untaken_stderr() -> Result<(), Box<dyn Error>> {
    let mut command = child("--noisy-child", Path::new(""))?;
    command.stderr(Stdio::piped());
    let mut handle = spawn(command)?;
    assert!(
        handle
            .io()
            .is_err_and(|error| error.kind() == io::ErrorKind::InvalidInput)
    );

    let mut stderr = handle.take_stderr().ok_or("missing stderr")?;
    assert!(handle.take_stderr().is_none());
    let reading = tokio::spawn(async move { copy(&mut stderr, &mut sink()).await });
    request_pid(&mut handle).await?;
    let status = handle.shutdown().await?;

    assert!(status.success(), "{status}");
    assert_eq!(reading.await??, OUTPUT_LEN as u64);

    Ok(())
}

pub async fn keep_the_stderr_setting_of_the_command(dir: &Path) -> Result<(), Box<dyn Error>> {
    let log = dir.join("stderr");
    let mut command = child("--noisy-child", dir)?;
    command.stderr(File::create(&log)?);
    let mut handle = spawn(command)?;

    assert!(handle.take_stderr().is_none());
    request_pid(&mut handle).await?;
    assert!(handle.shutdown().await?.success());
    assert_eq!(fs::metadata(log)?.len(), OUTPUT_LEN as u64);

    let mut command = child("--noisy-child", dir)?;
    command.stderr(Stdio::null());
    let mut handle = spawn(command)?;

    assert!(handle.take_stderr().is_none());
    let pid = request_pid(&mut handle).await?;
    if cfg!(target_os = "linux") {
        let child_stderr = Path::new("/proc").join(pid.to_string()).join("fd/2");
        assert_eq!(child_stderr.read_link()?, Path::new("/dev/null"));
    }
    assert!(handle.shutdown().await?.success());

    let mut handle = spawn(child("--saving-child", &dir.join("inherited"))?)?;
    assert!(handle.take_stderr().is_none());
    let pid = request_pid(&mut handle).await?;
    if cfg!(target_os = "linux") {
        let child_stderr = Path::new("/proc").join(pid.to_string()).join("fd/2");
        assert_eq!(
            child_stderr.read_link()?,
            Path::new("/proc/self/fd/2").read_link()?
        );
    }
    assert!(handle.shutdown().await?.success());

    Ok(())
}

// The child fills stdout before writing to the stderr pipe we took.
pub async fn shutdown_drains_stdout_after_taking_stderr() -> Result<(), Box<dyn Error>> {
    let mut command = child("--worker-child", Path::new(""))?;
    command.stderr(Stdio::piped());
    let mut handle = spawn(command)?;
    let mut stderr = handle.take_stderr().ok_or("missing stderr")?;
    request_pid(&mut handle).await?;

    let mut discard = sink();
    let (status, bytes) = tokio::join!(handle.shutdown(), copy(&mut stderr, &mut discard));
    assert_eq!(status?.code(), Some(7));
    assert_eq!(bytes?, OUTPUT_LEN as u64);

    Ok(())
}
