//! Runs this executable as both the parent and child. A custom harness keeps
//! test runner output off the child's JSON-RPC stream.

use std::{env, error::Error, process::Stdio, time::Duration};

use kelson_jsonrpc::{CodecError, FrameError, Message, NdjsonReader, NdjsonWriter, RawJson, ipc};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

// Limit for the whole parent test, after which it fails instead of hanging.
const TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    if env::args_os().nth(1).as_deref() == Some("--kelson-stdio-child".as_ref()) {
        return child().await;
    }

    timeout(TIMEOUT, parent()).await?
}

async fn parent() -> Result<(), Box<dyn Error>> {
    let mut child = Command::new(env::current_exe()?)
        .arg("--kelson-stdio-child")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().ok_or("missing child stdin")?;
    let mut output = BufReader::new(child.stdout.take().ok_or("missing child stdout")?);

    input
        .write_all(b"bad\n{\"jsonrpc\":\"2.0\",\"method\":\"ping\",\"id\":7}\r\n")
        .await?;
    let mut line = String::new();
    output.read_line(&mut line).await?;
    assert_eq!(line, "{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":\"pong\"}\n");

    drop(input);
    assert_eq!(output.read_line(&mut line).await?, 0);
    assert!(child.wait().await?.success());

    Ok(())
}

async fn child() -> Result<(), Box<dyn Error>> {
    let (input, output) = ipc::stdio();
    let mut reader = NdjsonReader::new(input);
    let mut writer = NdjsonWriter::new(output);
    assert!(matches!(
        reader.recv().await,
        Err(FrameError::Codec(CodecError::InvalidJson))
    ));
    let Some(Message::Request { id, method, .. }) = reader.recv().await? else {
        return Err("expected a request".into());
    };

    assert_eq!(method, "ping");
    writer
        .send(&Message::Success {
            id,
            result: RawJson::new("pong")?,
        })
        .await?;
    assert_eq!(reader.recv().await?, None);

    Ok(())
}
