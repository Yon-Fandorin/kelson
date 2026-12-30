//! Programs that exercise shutdown paths using the test executable.

use std::{
    env,
    error::Error,
    fs,
    io::{self, Write},
    path::Path,
    process,
    time::Duration,
};

use kelson_ipc::{Child, stdio};
#[cfg(unix)]
use rustix::process::{getpgid, getppid, setpgid};
#[cfg(unix)]
use tokio::signal::unix::{SignalKind, signal};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, Stdin, copy, sink},
    process::Command,
    time::{Instant, sleep},
};

// A child left behind after a failed assertion eventually exits on its own.
pub const CHILD_LIFETIME: Duration = Duration::from_secs(30);
pub const OUTPUT_LEN: usize = 1 << 20;
pub const SAVED: &str = "saved";
const SAVE_TIME: Duration = Duration::from_millis(500);

pub fn child(mode: &str, path: &Path) -> io::Result<Command> {
    let mut command = Command::new(env::current_exe()?);
    command.arg(mode).arg(path);

    Ok(command)
}

// The reply confirms that the child has finished setting up.
pub async fn request_pid(child: &mut Child) -> io::Result<u32> {
    let (reader, writer) = child.io()?;
    writer.write_u8(1).await?;
    writer.flush().await?;

    reader.read_u32().await
}

async fn answer_pid() -> io::Result<Stdin> {
    let (mut reader, mut writer) = stdio();
    assert_eq!(reader.read_u8().await?, 1);
    writer.write_u32(process::id()).await?;
    writer.flush().await?;

    Ok(reader)
}

pub async fn saving_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let mut reader = answer_pid().await?;
    copy(&mut reader, &mut sink()).await?;
    sleep(SAVE_TIME).await;
    fs::write(marker, SAVED)?;

    Ok(())
}

pub async fn worker_child() -> Result<(), Box<dyn Error>> {
    fill_pipes_after_eof(answer_pid().await?).await?;

    process::exit(7);
}

pub async fn chatty_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let (reader, _) = stdio();
    fill_pipes_after_eof(reader).await?;
    fs::write(marker, SAVED)?;

    process::exit(7);
}

// A failed write ends the child with a code other than 7.
async fn fill_pipes_after_eof(mut reader: Stdin) -> io::Result<()> {
    copy(&mut reader, &mut sink()).await?;

    let output = vec![b'x'; OUTPUT_LEN];
    let mut stdout = io::stdout();
    stdout.write_all(&output)?;
    stdout.flush()?;
    io::stderr().write_all(&output)
}

// Writes more than a pipe holds, without a newline, before reading a request.
pub async fn noisy_child() -> Result<(), Box<dyn Error>> {
    io::stderr().write_all(&vec![b'e'; OUTPUT_LEN])?;
    let mut reader = answer_pid().await?;
    copy(&mut reader, &mut sink()).await?;

    Ok(())
}

pub fn early_exit() -> Result<(), Box<dyn Error>> {
    io::stderr().write_all(b"diagnostic")?;

    process::exit(9);
}

pub async fn failing_child() -> Result<(), Box<dyn Error>> {
    let mut reader = answer_pid().await?;
    assert_eq!(reader.read_u8().await?, 2);

    process::exit(3);
}

// Ignores both EOF and SIGTERM.
pub async fn stubborn_child() -> Result<(), Box<dyn Error>> {
    #[cfg(unix)]
    let _ignored = signal(SignalKind::terminate())?;
    answer_pid().await?;
    sleep(CHILD_LIFETIME).await;

    Ok(())
}

#[cfg(unix)]
pub async fn terminating_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let mut terminate = signal(SignalKind::terminate())?;
    answer_pid().await?;

    terminate.recv().await;
    fs::write(marker, SAVED)?;

    process::exit(5);
}

pub fn parent(mode: &str, alive: &Path) -> Result<(), Box<dyn Error>> {
    let mut grandchild = process::Command::new(env::current_exe()?);
    grandchild.arg("--grandchild").arg(alive);
    if mode == "--exiting-parent" {
        grandchild.spawn()?;

        process::exit(6);
    }

    grandchild.status()?;

    Ok(())
}

pub async fn grandchild(alive: &Path) -> Result<(), Box<dyn Error>> {
    answer_pid().await?;
    wait_for_cleanup(alive).await?;
    io::stderr().write_all(SAVED.as_bytes())?;

    Ok(())
}

// Leaves a member in the original group so a group kill succeeds without reaching the parent.
#[cfg(unix)]
pub async fn moving_parent(alive: &Path) -> Result<(), Box<dyn Error>> {
    let mut member = process::Command::new(env::current_exe()?)
        .arg("--group-member")
        .arg(alive)
        .spawn()?;
    setpgid(None, Some(getpgid(getppid())?))?;
    answer_pid().await?;
    member.wait()?;

    wait_for_cleanup(alive).await
}

pub async fn wait_for_cleanup(alive: &Path) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + CHILD_LIFETIME;
    while alive.try_exists()? && Instant::now() < deadline {
        sleep(Duration::from_millis(50)).await;
    }

    Ok(())
}
