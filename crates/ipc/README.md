# kelson-ipc

Exchange bytes over standard I/O, a child process's pipes or a Unix socket.
Use Tokio's read and write methods to choose your own message format.
Unix sockets are available on Linux and macOS.

Add this to your `Cargo.toml`. It needs Rust 1.101 or later.

```toml
[dependencies]
kelson-ipc = "0.1"
```

The parent below asks a child for four bytes. Save the example as
`src/main.rs` and run `cargo run` to start both processes.

```rust,standalone_crate
use std::{env, io};

use kelson_ipc::{
    spawn, stdio,
    tokio::{io::{AsyncReadExt, AsyncWriteExt}, process::Command, runtime::Builder},
};

fn main() -> io::Result<()> {
    Builder::new_current_thread().enable_all().build()?.block_on(async {
        if env::args_os().nth(1).as_deref() == Some("--child".as_ref()) {
            let (mut input, mut output) = stdio();
            let mut request = [0; 4];
            input.read_exact(&mut request).await?;
            assert_eq!(&request, b"ping");
            output.write_all(b"pong").await?;
            return output.flush().await;
        }

        let mut command = Command::new(env::current_exe()?);
        command.arg("--child");
        let mut child = spawn(command)?;
        let (reader, writer) = child.io()?;
        writer.write_all(b"ping").await?;
        writer.flush().await?;

        let mut reply = [0; 4];
        reader.read_exact(&mut reply).await?;
        assert_eq!(&reply, b"pong");
        assert!(child.shutdown().await?.success());

        Ok(())
    })
}
```

If you set stderr to `Stdio::piped()`, take it with `child.take_stderr()`
before calling `child.io()`. Keep reading stderr while you exchange bytes
so the child cannot block on a full pipe.

`child.wait()` leaves stdin open. If the child replies after EOF, call
`writer.shutdown().await?` to close only stdin, read the reply from
`reader`, then call `child.wait().await?`.

`child.shutdown()` closes stdin and discards unread stdout and any stderr
you haven't taken. By default it waits three seconds before forcing the
child to exit. On Unix it first sends SIGTERM after those three seconds
and waits up to three more seconds if the signal succeeds. Dropping the
handle starts the same cleanup in the background.

By default only the direct child is stopped. Use `SpawnOptions::exit_timeout`
to change the wait and `SpawnOptions::process_group` to include descendants.
On Unix, descendants can survive if they leave the group or the direct
child exits first.

For a Unix socket, bind `UdsListener` to an absolute path in a private
directory you own (mode 0700). Both `accept` and `connect_uds` check the
peer's user ID before returning a stream.

## Documentation

[API documentation](https://docs.rs/kelson-ipc)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
