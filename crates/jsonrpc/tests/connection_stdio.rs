//! Runs a real child without test runner output on the protocol stream.

use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fs::{self, File},
    io::{self, Write},
    num::NonZeroUsize,
    panic::resume_unwind,
    path::Path,
    process::{self, Stdio},
    sync::mpsc,
    time::Duration,
};

use kelson_jsonrpc::{
    CodecError, Connection, ConnectionError, Id, Incoming, Line, Message, MessageLimit,
    NdjsonReader, NdjsonWriter, RawJson, TryRecvError, decode,
    error::{CodedError, Kind},
    extension,
    ipc::{self, SpawnOptions},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, Stdin, Stdout, copy, sink},
    process::Command,
    sync::mpsc as signals,
    time::{sleep, timeout},
};

// Enough to fill the stderr pipe several times over.
const NOISE_LEN: usize = 1 << 20;
const BURST: usize = 2048;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let mode = env::args_os().nth(1);
    if mode.as_deref() == Some("--child".as_ref()) {
        return child().await;
    }

    if mode.as_deref() == Some("--noisy-child".as_ref()) {
        return noisy_child().await;
    }

    if mode.as_deref() == Some("--diagnostic".as_ref()) {
        io::stderr().write_all(b"stopping")?;

        return Ok(());
    }

    if mode.as_deref() == Some("--burst".as_ref()) {
        let mut output = io::stdout().lock();
        for n in 0..BURST {
            writeln!(output, r#"{{"jsonrpc":"2.0","method":"{n}"}}"#)?;
        }

        return Ok(());
    }

    if mode.as_deref() == Some("--child-without-jsonrpc".as_ref()) {
        return child_without_jsonrpc().await;
    }

    timeout(Duration::from_secs(10), async {
        parent().await?;
        receive_the_entire_burst().await?;
        #[cfg(feature = "websocket")]
        refuse_a_close_code_over_stdio().await?;
        apply_the_builder_limit_to_a_child().await?;
        allow_a_child_without_jsonrpc().await?;
        refuse_to_use_an_untaken_stderr().await?;
        keep_the_stderr_setting_of_the_command().await?;
        take_stderr_after_disconnect().await?;
        hand_off_a_child_after_taking_stderr().await?;
        skip_the_exit_timeout_after_an_inspector_panic().await?;

        Ok(())
    })
    .await?
}

async fn receive_the_entire_burst() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--burst");
    let (seen, mut lines) = signals::channel(2);
    let client = Connection::builder()
        .receive_buffer_capacity(NonZeroUsize::MIN)
        .wait_when_full()
        .inspect_lines(move |_| {
            let _ = seen.try_send(());
        })
        .build_from_child(ipc::spawn(command)?)?;
    // Start draining only after the driver has tried to queue the second line.
    for _ in 0..2 {
        lines.recv().await.ok_or("missing line")?;
    }

    for n in 0..BURST {
        let Incoming::Notification { method, .. } = client.recv().await? else {
            return Err("expected notification".into());
        };
        assert_eq!(method, n.to_string());
    }

    assert!(matches!(client.recv().await, Err(ConnectionError::Closed)));
    assert!(client.shutdown().await?.ok_or("missing status")?.success());

    Ok(())
}

async fn parent() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--child");
    let (record, lines) = mpsc::channel();
    // The child ignores the end of stdin, so the client kills it at once.
    let client = Connection::builder()
        .inspect_lines(move |line| {
            let entry = match line {
                Line::Sent(bytes) => ("sent", decode(bytes)),
                Line::Received(bytes) => ("received", decode(bytes)),
            };

            let _ = record.send(entry);
        })
        .build_from_child(
            SpawnOptions::default()
                .exit_timeout(Duration::ZERO)
                .spawn(command)?,
        )?;

    let pid = client
        .call::<Value>("pid", ())
        .await?
        .as_u64()
        .ok_or("missing PID")?;
    assert_ne!(pid, u64::from(process::id()));
    let ("sent", Ok(Message::Request { id, method, .. })) = lines.try_recv()? else {
        return Err("expected the outgoing request".into());
    };
    assert_eq!(method, "pid");
    let ("received", Ok(Message::Success { id: reply, result })) = lines.try_recv()? else {
        return Err("expected the incoming reply".into());
    };
    assert_eq!(reply, id);
    assert_eq!(result, RawJson::new(&pid)?);
    assert!(lines.try_recv().is_err());
    #[cfg(target_os = "linux")]
    {
        // An inherited stderr is the same file in both processes.
        let child_stderr = Path::new("/proc").join(pid.to_string()).join("fd/2");
        assert_eq!(
            child_stderr.read_link()?,
            Path::new("/proc/self/fd/2").read_link()?
        );
    }

    let status = client.shutdown().await?.ok_or("missing status")?;
    assert!(!status.success(), "{status}");

    #[cfg(target_os = "linux")]
    {
        assert!(Path::new("/proc/self").try_exists()?);
        assert!(!Path::new(&format!("/proc/{pid}")).try_exists()?);
    }

    Ok(())
}

#[cfg(feature = "websocket")]
async fn refuse_a_close_code_over_stdio() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--child");
    let client = Connection::from_child(
        SpawnOptions::default()
            .exit_timeout(Duration::ZERO)
            .spawn(command)?,
    )?;
    client.call::<u32>("pid", ()).await?;
    let mut pending = client.call_stream("wait", ()).await?;

    let result = client.close_with(1000, "done").await;
    assert!(
        matches!(&result, Err(ConnectionError::Unsupported)),
        "{result:?}"
    );
    assert!(matches!(pending.recv().await, Err(ConnectionError::Closed)));

    Ok(())
}

async fn apply_the_builder_limit_to_a_child() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--child");
    let limit = MessageLimit::new(256)?;
    let client = Connection::builder()
        .max_message_size(limit)
        .build_from_child(
            SpawnOptions::default()
                .exit_timeout(Duration::ZERO)
                .spawn(command)?,
        )?;

    let sent = client
        .notify(&json!({"method": "large", "params": ["x".repeat(300)]}))
        .await;
    assert!(
        matches!(sent, Err(ConnectionError::Invalid(CodecError::TooLarge))),
        "{sent:?}"
    );
    client.call::<Value>("pid", ()).await?;
    client.shutdown().await?;

    Ok(())
}

async fn allow_a_child_without_jsonrpc() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--child-without-jsonrpc");
    let client = Connection::builder()
        .allow_missing_jsonrpc()
        .build_from_child(ipc::spawn(command)?)?;

    assert_eq!(client.call::<Value>("hello", ()).await?, true);
    client.shutdown().await?;

    Ok(())
}

async fn refuse_to_use_an_untaken_stderr() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--noisy-child").stderr(Stdio::piped());
    let mut client = Connection::from_child(ipc::spawn(command)?)?;
    assert!(matches!(
        client.try_recv(),
        Err(TryRecvError::Connection(ConnectionError::StderrNotTaken))
    ));

    // The child answers nothing until its stderr is read, so each of these would hang. It also
    // fails unless the first message that reaches it is the `pid` request below.
    let unserializable = BTreeMap::from([((1, 2), 3)]);
    let refused = [
        client.call::<Value>("early", ()).await.map(drop),
        client.notify(&json!({"method": "early"})).await,
        // This is no notification, but the untaken stderr is reported first.
        client.notify(&json!(false)).await,
        client.respond(Id::Number(1.into()), Ok(json!(null))).await,
        client.recv().await.map(drop),
        client.serve(async |_| Ok(json!(null))).await,
        client.initialize(extension::initialize()).await.map(drop),
        client.call_stream("early", ()).await.map(drop),
        client
            .call::<Value>("early", &unserializable)
            .await
            .map(drop),
        client.call_stream("early", &unserializable).await.map(drop),
        client.respond(Id::Null, Ok(&unserializable)).await,
        client.subscribe(&["topic"], None).await.map(drop),
        client
            .resume("session", extension::initialize())
            .await
            .map(drop),
    ];
    for result in refused {
        let Err(error @ ConnectionError::StderrNotTaken) = result else {
            return Err(format!("expected a refusal, got {result:?}").into());
        };
        assert_eq!(error.kind(), Kind::Internal);
    }

    let mut stderr = client.take_stderr().ok_or("missing stderr")?;
    assert!(client.take_stderr().is_none());
    let reading = tokio::spawn(async move { copy(&mut stderr, &mut sink()).await });
    client.call::<Value>("pid", ()).await?;
    let status = client.shutdown().await?.ok_or("missing status")?;

    assert!(status.success(), "{status}");
    assert_eq!(reading.await??, NOISE_LEN as u64);

    Ok(())
}

async fn keep_the_stderr_setting_of_the_command() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("stderr");
    let mut command = Command::new(env::current_exe()?);
    command.arg("--noisy-child").stderr(File::create(&log)?);
    let mut client = Connection::from_child(ipc::spawn(command)?)?;

    assert!(client.take_stderr().is_none());
    client.call::<Value>("pid", ()).await?;
    client.shutdown().await?;
    assert_eq!(fs::metadata(log)?.len(), NOISE_LEN as u64);

    let mut command = Command::new(env::current_exe()?);
    command.arg("--noisy-child").stderr(Stdio::null());
    let mut client = Connection::from_child(ipc::spawn(command)?)?;

    assert!(client.take_stderr().is_none());
    let pid = client.call::<Value>("pid", ()).await?;
    if cfg!(target_os = "linux") {
        let child_stderr = Path::new("/proc").join(pid.to_string()).join("fd/2");
        assert_eq!(child_stderr.read_link()?, Path::new("/dev/null"));
    }

    client.shutdown().await?;

    Ok(())
}

async fn take_stderr_after_disconnect() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--diagnostic").stderr(Stdio::piped());
    let mut client = Connection::from_child(ipc::spawn(command)?)?;
    client.on_disconnect().await;
    let status = client.wait_child().await?.ok_or("missing status")?;
    assert!(status.success(), "{status}");
    assert!(matches!(
        client.recv().await,
        Err(ConnectionError::StderrNotTaken)
    ));

    let mut stderr = client.take_stderr().ok_or("missing stderr")?;
    let mut diagnostic = String::new();
    stderr.read_to_string(&mut diagnostic).await?;
    assert_eq!(diagnostic, "stopping");
    assert!(matches!(client.recv().await, Err(ConnectionError::Closed)));
    assert_eq!(client.shutdown().await?, Some(status));

    Ok(())
}

async fn hand_off_a_child_after_taking_stderr() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--noisy-child").stderr(Stdio::piped());
    let mut child = ipc::spawn(command)?;
    let mut stderr = child.take_stderr().ok_or("missing stderr")?;
    let mut client = Connection::from_child(child)?;
    assert!(client.take_stderr().is_none());

    let reading = tokio::spawn(async move { copy(&mut stderr, &mut sink()).await });
    client.call::<u32>("pid", ()).await?;
    assert!(client.shutdown().await?.ok_or("missing status")?.success());
    assert_eq!(reading.await??, NOISE_LEN as u64);

    Ok(())
}

async fn skip_the_exit_timeout_after_an_inspector_panic() -> Result<(), Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.arg("--child").stderr(Stdio::piped());
    let child = SpawnOptions::default()
        .exit_timeout(Duration::from_secs(20))
        .spawn(command)?;
    let mut client = Connection::builder()
        .inspect_lines(|line| {
            if let Line::Received(_) = line {
                resume_unwind(Box::new("inspector failed"));
            }
        })
        .build_from_child(child)?;
    let mut stderr = client.take_stderr().ok_or("missing stderr")?;
    assert!(matches!(
        client.call::<Value>("pid", ()).await,
        Err(ConnectionError::Closed)
    ));
    assert!(client.shutdown().await.is_err());
    // EOF confirms termination even if the driver failed before the supervisor ran.
    timeout(Duration::from_secs(5), copy(&mut stderr, &mut sink())).await??;

    Ok(())
}

async fn child() -> Result<(), Box<dyn Error>> {
    let (_reader, _writer) = answer_pid().await?;

    // The sleep is bounded, so that a client that fails to stop the child does not leave it
    // behind.
    sleep(Duration::from_secs(30)).await;

    Ok(())
}

// Writes more than a pipe holds, without a newline, before it reads any request.
async fn noisy_child() -> Result<(), Box<dyn Error>> {
    io::stderr().write_all(&vec![b'e'; NOISE_LEN])?;

    let (mut reader, _writer) = answer_pid().await?;
    while reader.recv().await?.is_some() {}

    Ok(())
}

async fn answer_pid() -> Result<(NdjsonReader<Stdin>, NdjsonWriter<Stdout>), Box<dyn Error>> {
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

    Ok((reader, writer))
}

// Answers one request without the `jsonrpc` member, which `NdjsonWriter` always writes.
async fn child_without_jsonrpc() -> Result<(), Box<dyn Error>> {
    let (input, _output) = ipc::stdio();
    let mut reader = NdjsonReader::new(input);
    let Some(Message::Request { id, .. }) = reader.recv().await? else {
        return Err("expected request".into());
    };

    let mut output = io::stdout();
    writeln!(output, "{}", json!({"id": id, "result": true}))?;
    output.flush()?;
    while reader.recv().await?.is_some() {}

    Ok(())
}
