# kelson-websocket

Exchange WebSocket text messages on Tokio and in browsers. With the `json`
feature, choose a Serde type each time you send or receive. Read the text
directly when you need the original whitespace, number spelling or line breaks.

The default limit is 4 MiB per message in either direction. A binary message
or JSON decode error consumes one message. An oversized incoming message ends
the connection. If both peers can send large messages at once, use `split`
and keep receiving while you send.

## Tokio

Add these dependencies to `Cargo.toml`. Use Rust 1.101 or later.

```toml
[dependencies]
kelson-websocket = "0.1"
tokio = { version = "1", features = ["macros", "net", "rt", "time"] }
```

This Tokio client sends a line and waits up to ten seconds for the first reply.
It keeps the reply even if the peer takes too long to close.

```rust,no_run
use std::{error::Error, time::Duration};

use kelson_websocket::{Connector, WebSocketError};
use tokio::time::timeout;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let (socket, reply) = timeout(Duration::from_secs(10), async {
        let mut socket = Connector::default()
            .max_message_size(1024 * 1024)
            .connect("ws://127.0.0.1:8080/feed")
            .await?;
        socket.send_text("start").await?;
        let reply = socket.recv_text().await?;
        Ok::<_, WebSocketError>((socket, reply))
    })
    .await??;

    if let Some(text) = reply {
        println!("{text}");
        let _ = timeout(Duration::from_secs(2), socket.close()).await;
    }
    Ok(())
}
```

Tokio clients accept `ws://` on loopback by default. Enable `tls` for `wss://`
with the operating system's certificate checks. To use your own TLS settings,
such as a private CA or a client certificate, pass a `rustls::ClientConfig` to
`Connector::tls_config`. The `rustls` feature is enough for that. Enable a
crypto provider on your `rustls` dependency and pass it to
`ClientConfig::builder_with_provider`. If you use only the `rustls` feature and
need TLS 1.2, enable `tls12` on your `rustls` dependency.

Use `Connector::connect_stream` for a stream you have already connected and
secured, such as one through a proxy.

For a dedicated server port, call `WebSocket::accept` with the allowed browser
origins. On an axum route, enable `axum` and check the Origin and credentials
before calling `WebSocketUpgrade::on_upgrade`.

## JSON

Enable `json` and add Serde to derive the message type.

```toml
kelson-websocket = { version = "0.1", features = ["json"] }
serde = { version = "1", features = ["derive"] }
```

This client asks an echo server to return the same JSON object.

```rust,no_run
# #[cfg(feature = "json")]
# mod example {
use kelson_websocket::{WebSocketError, connect};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Note {
    text: String,
}

async fn echo(text: String) -> Result<Option<Note>, WebSocketError> {
    let mut socket = connect("ws://127.0.0.1:8080/echo").await?;
    socket.send_json(&Note { text }).await?;
    socket.recv_json::<Note>().await
}
# }
# fn main() {}
```

## Browser

The browser handles headers and certificates. Use `wss://` for remote hosts.
`connect` has no built-in timeout. The async export below uses
`wasm-bindgen-futures` to run on the browser event loop without Tokio.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
kelson-websocket = "0.1"
wasm-bindgen = "0.2"
wasm-bindgen-futures = "0.4"
```

Save this as `src/lib.rs` in a crate named `echo`.

```rust,ignore
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub async fn echo(url: String, text: String) -> Result<Option<String>, JsError> {
    let mut socket = kelson_websocket::connect(&url).await?;
    socket.send_text(text).await?;
    Ok(socket.recv_text().await?)
}
```

Use the `wasm-bindgen` CLI version in your `Cargo.lock`.

```sh
cargo build --lib --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir public target/wasm32-unknown-unknown/debug/echo.wasm
```

Serve `public/index.html` over HTTP and point it at an echo server that
allows the page's origin.

```html
<script type="module">
  import init, { echo } from "./echo.js";
  await init();
  console.log(await echo("ws://127.0.0.1:8080/echo", "hello"));
</script>
```

## Documentation

Select `wasm32-unknown-unknown` under Platform in the
[API documentation](https://docs.rs/kelson-websocket) for the browser API.

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
