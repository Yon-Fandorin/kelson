//! Child programs that exercise the client's shutdown paths.

use std::{
    env,
    error::Error,
    fs,
    io::{self, Write},
    path::Path,
    process,
    time::Duration,
};

use kelson_jsonrpc::{Message, NdjsonReader, NdjsonWriter, RawJson, ipc};
#[cfg(unix)]
use rustix::process::{Signal, getpgid, getpid, getppid, kill_process, setpgid};
#[cfg(unix)]
use tokio::signal::unix::{SignalKind, signal};
use tokio::{
    io::{Stdin, Stdout},
    process::Command,
    time::{Instant, sleep},
};

// Far longer than any wait here. A child that a broken client leaves running ends by itself.
pub const CHILD_LIFETIME: Duration = Duration::from_secs(30);

// Enough to fill a pipe several times over.
const OUTPUT_LEN: usize = 1 << 20;

// What the child writes to its marker once its work is done.
pub const SAVED: &str = "saved";

// How long a saving child works after its stdin ends.
const SAVE_TIME: Duration = Duration::from_millis(500);

pub fn child(mode: &str, marker: &Path) -> io::Result<Command> {
    let mut command = Command::new(env::current_exe()?);
    command.arg(mode).arg(marker);

    Ok(command)
}

pub fn parent(parent: &str, marker: &Path) -> Result<(), Box<dyn Error>> {
    let mut grandchild = process::Command::new(env::current_exe()?);
    grandchild.arg("--grandchild").arg(marker);
    if parent == "--exiting-parent" {
        grandchild.spawn()?;

        process::exit(6);
    }

    grandchild.status()?;

    Ok(())
}

pub async fn grandchild(alive: &Path) -> Result<(), Box<dyn Error>> {
    let _stdio = answer_first_request().await?;
    wait_for_cleanup(alive).await?;
    io::stderr().write_all(SAVED.as_bytes())?;

    Ok(())
}

// Leave a process in the original group so a group kill succeeds without reaching us.
#[cfg(unix)]
pub async fn moving_parent(alive: &Path) -> Result<(), Box<dyn Error>> {
    let mut member = process::Command::new(env::current_exe()?)
        .arg("--group-member")
        .arg(alive)
        .spawn()?;
    setpgid(None, Some(getpgid(getppid())?))?;
    let _stdio = answer_first_request().await?;
    member.wait()?;

    wait_for_cleanup(alive).await
}

// The directory disappears even if the test fails.
pub async fn wait_for_cleanup(alive: &Path) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + CHILD_LIFETIME;
    while alive.try_exists()? && Instant::now() < deadline {
        sleep(Duration::from_millis(50)).await;
    }

    Ok(())
}

#[cfg(target_os = "linux")]
pub async fn pid_child(exit_after_final_response: bool) -> Result<(), Box<dyn Error>> {
    let (input, output) = ipc::stdio();
    let mut reader = NdjsonReader::new(input);
    let mut writer = NdjsonWriter::new(output);
    let Some(Message::Request { id, method, .. }) = reader.recv().await? else {
        return Err("expected request".into());
    };

    assert_eq!(method, "pid");
    writer
        .send(&Message::Success {
            id,
            result: RawJson::new(&process::id())?,
        })
        .await?;

    if !exit_after_final_response {
        // The sleep is bounded, so that a client that fails to stop the child does not leave it
        // behind.
        sleep(Duration::from_secs(30)).await;

        return Ok(());
    }

    let Some(Message::Request { id, method, .. }) = reader.recv().await? else {
        return Err("expected final request".into());
    };
    assert_eq!(method, "finish");
    writer
        .send(&Message::Success {
            id,
            result: RawJson::new("final response")?,
        })
        .await?;
    for method in ["first", "last"] {
        writer
            .send(&Message::Notification {
                method: method.into(),
                params: None,
            })
            .await?;
    }

    assert!(
        matches!(reader.recv().await?, Some(Message::Notification { method, .. }) if method == "exit")
    );

    Ok(())
}

// Saves its work once stdin ends.
pub async fn saving_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let (mut reader, _writer) = answer_first_request().await?;
    while reader.recv().await?.is_some() {}

    sleep(SAVE_TIME).await;
    fs::write(marker, SAVED)?;

    Ok(())
}

// Breaks the connection with an invalid line, then behaves like the saving child.
pub async fn hangup_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let (mut reader, _writer) = answer_first_request().await?;
    let mut stdout = io::stdout();
    stdout.write_all(b"not json\n")?;
    stdout.flush()?;
    while reader.recv().await?.is_some() {}

    sleep(SAVE_TIME).await;
    fs::write(marker, SAVED)?;

    Ok(())
}

// Fills both pipes once stdin ends. A failed write ends it with a code other than 7.
pub async fn chatty_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let (input, _output) = ipc::stdio();
    let mut reader = NdjsonReader::new(input);
    while reader.recv().await?.is_some() {}

    let output = vec![b'x'; OUTPUT_LEN];
    let mut stdout = io::stdout();
    stdout.write_all(&output)?;
    stdout.flush()?;
    io::stderr().write_all(&output)?;
    fs::write(marker, SAVED)?;

    process::exit(7);
}

// Ignores the end of stdin and saves its work on SIGTERM.
#[cfg(unix)]
pub async fn terminating_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let mut terminate = signal(SignalKind::terminate())?;
    let _stdio = answer_first_request().await?;

    terminate.recv().await;
    fs::write(marker, SAVED)?;

    process::exit(5);
}

// Ignores both the end of stdin and SIGTERM.
pub async fn stubborn_child() -> Result<(), Box<dyn Error>> {
    // A registered handler keeps SIGTERM from ending the process.
    #[cfg(unix)]
    let _ignored = signal(SignalKind::terminate())?;
    let _stdio = answer_first_request().await?;

    sleep(CHILD_LIFETIME).await;

    Ok(())
}

pub async fn failing_child() -> Result<(), Box<dyn Error>> {
    let (mut reader, _writer) = answer_first_request().await?;
    reader.recv().await?;

    process::exit(3);
}

// SIGUSR1 ends the process without a core dump, and the client never sends it. SIGHUP would not
// do, since a child started under `nohup` ignores it.
#[cfg(unix)]
pub async fn signaled_child() -> Result<(), Box<dyn Error>> {
    let (mut reader, _writer) = answer_first_request().await?;
    reader.recv().await?;
    kill_process(getpid(), Signal::USR1)?;

    Ok(())
}

// Answers the first request, which tells the parent that the child is set up.
async fn answer_first_request()
-> Result<(NdjsonReader<Stdin>, NdjsonWriter<Stdout>), Box<dyn Error>> {
    let (input, output) = ipc::stdio();
    let mut reader = NdjsonReader::new(input);
    let mut writer = NdjsonWriter::new(output);
    let Some(Message::Request { id, .. }) = reader.recv().await? else {
        return Err("expected request".into());
    };

    writer
        .send(&Message::Success {
            id,
            result: RawJson::new(&process::id())?,
        })
        .await?;

    Ok((reader, writer))
}
