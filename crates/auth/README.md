# kelson-auth

Check loopback requests, browser origins and Unix socket peer credentials. Use
`LocalGate` for HTTP requests to a loopback listener, `allows_origin` for a
WebSocket upgrade and `check_same_user` for a Tokio Unix socket (Linux and
macOS). The HTTP checks work with any HTTP/1.1 server.

Add this to your `Cargo.toml`. It needs Rust 1.101 or later.

```toml
[dependencies]
kelson-auth = "0.1"
```

```rust
use kelson_auth::{
    Destination, LocalGate, Origin, Refusal,
    http::{Request, header},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A reverse proxy on this computer serves the app as `https://app.example.org`.
    let app: Origin = "https://app.example.org".parse()?;
    let gate = LocalGate::new("127.0.0.1:8080".parse()?)?.proxied_origins([app.clone()]);
    let peer = "127.0.0.1:50000".parse()?;

    let mut request = Request::post("/")
        .header(header::HOST, "app.example.org")
        .header(header::ORIGIN, "https://app.example.org")
        .body(())?;
    assert_eq!(gate.check(peer, &request), Ok(Destination::Proxied(app)));

    request.headers_mut().insert(header::ORIGIN, "https://other.example".parse()?);
    assert_eq!(gate.check(peer, &request), Err(Refusal::Origin));

    // A program such as curl asks the listener itself, without an Origin.
    let request = Request::get("/").header(header::HOST, "127.0.0.1:8080").body(())?;
    let listener = gate.check(peer, &request)?;
    assert_eq!(listener.origin().to_string(), "http://127.0.0.1:8080");

    Ok(())
}
```

To use the gate in axum middleware, add `axum = "0.8"` under `[dependencies]`
in your application's `Cargo.toml`.

```rust,ignore
use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use kelson_auth::LocalGate;

async fn check_local(
    State(gate): State<LocalGate>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    gate.check(peer, &request).map_err(|_| StatusCode::FORBIDDEN)?;

    Ok(next.run(request).await)
}
```

Build the gate from the listener's `local_addr()` after binding. Add
`.layer(axum::middleware::from_fn_with_state(gate, check_local))` after the
last route. Routes added later skip the check. Serve the router with
`into_make_service_with_connect_info::<SocketAddr>()` to get the peer address.

The gate refuses any request whose target has an authority. This includes
most HTTP/2 requests. A reverse proxy must pass on the Host that the browser
sent. By default, nginx replaces it.

Host has to name the listener, as `127.0.0.1`, `[::1]`, `localhost` or its own
IP address with its port, or a proxied origin that you list. An Origin other than
`null` has to name the same address. The gate treats a single `Origin: null`
as absent only with a single `Sec-Fetch-Site: same-origin` header.
Without Origin, `Sec-Fetch-Site` may be absent or have a single value of
`same-origin` or `none`. The gate also allows `same-site` or `cross-site`
when a link or redirect opens a whole page with a `GET`.

`Destination` says which address the request named. It does not tell you
where the request came from. Another site can send a user to any `GET`, so
do not change state when answering one.

Use `allows_origin` when every supplied Origin must match your list. It rejects
`null` and accepts a missing Origin only with a single `Upgrade: websocket` header.

These checks cannot tell who the user is. A local program can send any Host and
Origin it likes, so authenticate sensitive operations separately.
If your service accepts one token that you chose, create a `BearerToken` once
and return HTTP 401 when `matches(request.headers())` is `false`. For other
tokens, use `bearer_token(request.headers())` to read the token, then verify it
in your application. On `Ok(None)` you can try a cookie. On `Err(InvalidBearer)`
return HTTP 401.

## Documentation

[API documentation](https://docs.rs/kelson-auth)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
