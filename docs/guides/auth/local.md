# Limit access to a local service

[All guides](../README.md)

Use `Http::local_only()` for an API that only this computer reaches, and
`Http::proxied_origins` when a [reverse proxy on this
computer](#put-a-reverse-proxy-in-front) serves it under other addresses. The
check keeps out pages of other sites, including a page that reaches the
listener by DNS rebinding. It is no login: a program that reaches the listener
or the proxy can set any header, so authenticate users separately before
granting access to private data. For bearer tokens, add `kelson-auth = "0.1"`.
[`kelson_auth::BearerToken`](../../../crates/auth/README.md) checks for one token
that you chose. To verify other tokens in your application, read them with
`kelson_auth::bearer_token(request.headers())`. Do not change data when
answering a GET.

## Try a local HTTP endpoint

Run `cargo new --bin local-api`. Add these lines under `[dependencies]` in
`local-api/Cargo.toml`.

```toml
kelson = { version = "0.1", features = ["http"] }
tokio = { version = "1", features = ["macros", "rt"] }
```

Create `local-api/kelson.toml`.

```toml
[listen]
http = "127.0.0.1:8080"
```

Replace `local-api/src/main.rs` with the following code.

```rust
use kelson::{
    App, RunError,
    http::{
        Http,
        axum::{Router, routing::post},
    },
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let routes = Router::new().route("/ping", post(|| async { "pong" }));
    App::new("local-api")
        .http(Http::new(routes).local_only())
        .run()
        .await
}
```

Run `cargo run` in `local-api`. Once you see `HTTP listening`, try these
requests in another terminal. If the port is busy, change it in the file
and set `port` to the same number.

```sh
port=8080
url="http://127.0.0.1:$port"
curl -i -X POST -H "Origin: $url" "$url/ping"
curl -i -X POST -H 'Origin: https://other.example' "$url/ping"
curl -i -X POST -H "Host: rebound.example:$port" "$url/ping"
curl -i "http://localhost:$port/health/ready"
curl -i -H 'Sec-Fetch-Site: cross-site' "$url/health/ready"
```

Expect 200 with `pong`, two 403 responses, 200 once ready and a last 403. The
refused requests look like those of a page of another site, of a page that a
DNS name leads here, and of an image or script tag on another site. Press
Ctrl+C to stop the service.

## What the gate checks

The [HTTP service](../http/service.md) leaves this policy off by default.
When enabled, `Http::serve` checks for a loopback address before binding.
`Http::serve_with_listener` checks the address of the bound listener. Both
require the following on each request.

- The request target has no authority. Use a path such as `/ping`. Most
  HTTP/2 requests include an authority, so `LocalGate` refuses them.
- The TCP peer is a loopback address.
- One Host names an address of this service: the listener as `127.0.0.1`,
  `[::1]`, `localhost` or its own IP address with the port that it bound, which
  may be left out if it is 80, or a
  [proxied origin](#put-a-reverse-proxy-in-front).
- A non-`null` [Origin](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Origin)
  must be the only Origin and name the same address as Host. The listener's
  origins use `http`. `Origin: null` is refused, except from a page of this
  service as described below.

So a page at `http://localhost:8080` cannot send a write to
`http://127.0.0.1:8080`, nor can a page opened as `http://[::1]:8080`, which
another program may serve.

A request may leave out Origin. Browsers send it with every method but GET and
HEAD and with every WebSocket upgrade, so a request without it is a read or
comes from a program. On such a request the browser says which page asked in
[`Sec-Fetch-Site`](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Sec-Fetch-Site).

| `Sec-Fetch-Site` without Origin | Typical sender | Result |
| --- | --- | --- |
| Not sent | `curl` and other programs, older browsers, any browser at an `http` proxied origin | Allowed |
| `none` | A typed address, a bookmark, a link opened from another app, even after a redirect, or a page that Chromium prefetches for another site | Allowed |
| `same-origin` | A page that this service serves | Allowed |
| `same-site` or `cross-site` on a GET with `Sec-Fetch-Mode: navigate` and `Sec-Fetch-Dest: document` | A link or redirect that opens the page in place of another | Allowed |
| `same-site` or `cross-site` otherwise | An image, script, frame or fetch of another page | 403 |

A page of another site can therefore send the user to any GET here, although it
cannot read the response. Treat every GET as something an outsider can trigger. A program on this machine that sends
requests to addresses others give it, such as a webhook sender, can reach every
route here, a POST included.

Browsers send `Sec-Fetch-Site` only to HTTPS addresses and to this computer, so
a page of another site can make one send a GET through an `http`
[proxied origin](#put-a-reverse-proxy-in-front) with an image tag. Browsers
before Chrome 76, Firefox 90 and Safari 16.4 do not send it at all. In these
cases the page cannot read the response, but it can run the response as a
script or show it in a frame, and the handler still runs. Very old browsers
also leave Origin out of a form POST, which then passes.

A page served with `Referrer-Policy: no-referrer` sends `Origin: null` with its
own form posts, so the gate treats a single `Origin: null` as absent only with
a single `Sec-Fetch-Site: same-origin`. Through an `http`
[proxied origin](#put-a-reverse-proxy-in-front), where browsers send no
`Sec-Fetch-Site`, those posts are refused.

A sign-in in which another site posts back to this service, such as OpenID
Connect `form_post` or SAML, does not work behind this check, which refuses the
other site's Origin.

A port in the Host of a proxied origin must be that origin's when the request
has no Origin. A page that DNS leads to the listener itself sends the
listener's port there, and the gate refuses it. It cannot tell such a page
apart when the listener uses port 80, which browsers leave out of Host, or the
port of a listed origin, so give the listener a port of its own.
The listener takes precedence over listed origins. On port 80, `Host: localhost`
names the listener even if you list `https://localhost`.

A failed check returns 403 before health probes or handlers run, and the
service leaves the request body unread. The response does not say why. The
service logs the reason at the `debug` level.

Each accepted request carries a `Destination` extension, which a handler can
take with `axum::Extension`. It says which address the request named, as
`Destination::Listener` or `Destination::Proxied`. It does not say where the
request came from. A proxy that replaces Host or passes on any Host, or a port
forward such as `ssh -L`, lets a request from another computer name the
listener, so do not take `Listener` for a check of who the user is.

`Http::serve` and `Http::serve_with_listener` supply the listener and peer
information. Only the gates they build use the list from
`Http::proxied_origins`. If you use `into_router` with axum, build
`kelson_http::LocalGate::new(listener.local_addr()?)?`, add it to the
returned router with `.layer(axum::Extension(gate))` and call
`.into_make_service_with_connect_info::<std::net::SocketAddr>()`.
Give such a gate the proxied origins with `LocalGate::proxied_origins`.
The router denies requests if either extension is missing.

`Http::layer` runs before `local_only`. For example, a `CorsLayer` added
with `Http::new(routes).layer(cors)` answers OPTIONS without a local check.
Put middleware that requires the check on `routes` instead.

## If the service serves pages

- Send `Content-Security-Policy: frame-ancestors 'none'` so that no page can
  frame them.
- Send `Cross-Origin-Opener-Policy: same-origin`, or `same-origin-allow-popups`
  if a page signs in through a popup, and check `event.origin` in every
  `message` listener. Without the header, a site that opens a page of yours in
  a new window can count its frames and exchange `postMessage` calls with it.
  Browsers apply the header only on HTTPS and on this computer.
- Leave navigations to the browser in a service worker: in its `fetch` listener,
  return without calling `respondWith` when `event.request.mode` is `navigate`.
  A worker that passes them on with `fetch(event.request)` sends them as its
  own. In Firefox and WebKit a form post of another site can then pass as one of
  yours, and in Chromium a link of another site gets 403.

## Put a reverse proxy in front

Keep the listener on loopback and run the proxy on the same computer. List each
address that users open as an origin, with its scheme and any port other than
the default one. In the example above, `main` becomes:

```rust
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let routes = Router::new().route("/ping", post(|| async { "pong" }));
    let app: Origin = "https://app.example.org".parse()?;
    App::new("local-api")
        .http(Http::new(routes).proxied_origins([app]))
        .run()
        .await?;

    Ok(())
}
```

Import `kelson::http::Origin` in place of `kelson::RunError`. A service usually
reads this list from its own settings and parses each entry at startup. Text
such as `app.example.org` without a scheme, or with a path or a wildcard, fails
with a reason. The list names addresses of this service. It is not a CORS allow
list, so adding another site's origin does not let its pages call the service.

### What the proxy has to do

Pass on the Host that the browser sent:

| Proxy | Setting |
| --- | --- |
| nginx | `proxy_set_header Host $host;` |
| Apache | `ProxyPreserveHost On` |
| Caddy | Passes Host on by default |

nginx's `$host` leaves out the port, and the gate then compares only the name.
An origin on `localhost` or a loopback address with a port other than the
default one needs that port in Host, so write it there, as in `$host:8443`.
`$http_host` would also pass on a Host that differs from the name that nginx
matched.

Serve only your own names, because a client from outside can send the proxy any
Host. Otherwise a client can name the listener and pass as
`Destination::Listener`.

Serve each name over HTTPS only: redirect `http` to `https` and send
`Strict-Transport-Security`. Without an Origin the gate takes the scheme from
your list, so a GET sent over `http` reports an `https` origin. Someone who
controls the DNS answers for the name can also serve a page from
`http://app.example.org`, point the name at this computer and read what your
proxy's plain port answers.

Keep the proxy's connection to this service on HTTP/1.1. A request over HTTP/2
usually names its address in the request target, which `LocalGate` refuses.

### nginx

This configuration does all of the above and passes WebSockets on. It belongs in
the `http` block, as a file in `conf.d` does, and needs nginx 1.19.4 or later.
Put your name and certificate in, and remove the default site of your package if
it also claims `default_server`.

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

# Drop requests for any other name.
server {
    listen 80 default_server;
    listen 443 ssl default_server;
    ssl_reject_handshake on;
    return 444;
}

server {
    listen 80;
    server_name app.example.org;
    return 301 https://$host$request_uri;
}

server {
    listen 443 ssl;
    server_name app.example.org;
    ssl_certificate     /etc/nginx/tls/app.example.org.crt;
    ssl_certificate_key /etc/nginx/tls/app.example.org.key;
    add_header Strict-Transport-Security "max-age=31536000" always;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        # A block with its own proxy_set_header lines inherits none, so keep
        # them together.
        proxy_set_header Host       $host;
        proxy_set_header Upgrade    $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
    }
}
```

nginx closes a WebSocket on which the service sends nothing for 60 seconds, so
send pings more often or raise `proxy_read_timeout`.

### A proxy that replaces Host

A proxy that replaces Host with the address of the listener makes a forwarded
request look like one to the listener. With proxied origins listed, the gate
refuses such a request if it has a forwarding header (`Forwarded`, `Via`,
`X-Real-IP` or `X-Forwarded-*`), which Apache adds, or one of your origins in
Origin, as most writes of a browser do. nginx adds no such header unless you
configure one, so a request without Origin, such as an address typed in a
browser, a read from one of your pages or a request of another program, can then
pass from outside as `Destination::Listener`. The same headers make the gate
refuse a development tool that adds them to its requests to the listener.

## WebSockets and Unix sockets

A WebSocket upgrade needs no further Origin check if the
[gate's rules](#what-the-gate-checks) suffice. If every supplied Origin must
match your list, call [`kelson_auth::allows_origin`](../../../crates/auth/src/websocket.rs).
It rejects `null` and checks a single Origin against your list of `Origin`
values, which you parse from trusted text such as `https://app.example.org`.
It does not check the TCP peer. Bind to loopback for local use and authenticate
the caller, since a program can send any Origin.

Browsers send the header on every WebSocket upgrade, so `allows_origin` accepts
a missing Origin with a single `Upgrade: websocket`. Other requests need the header,
and so does a WebSocket over HTTP/2, which has no `Upgrade: websocket` header.
[`WebSocket::accept`](../rpc/json-rpc.md) applies this check and also rejects
URL queries.

On Linux and macOS, [`kelson_ipc::UdsListener::accept` and
`kelson_ipc::connect_uds`](../rpc/json-rpc.md#raw-unix-streams) return Unix streams.
Both ends check the peer's user ID against the local effective user ID
before returning a stream. Keep the socket in a private directory you
control. A different user gives `PermissionDenied`.
If the OS cannot read the credentials, the operation returns the OS error.
The listener can accept another connection.

In a Linux user namespace, the kernel reports all unmapped user IDs as one
overflow ID, usually 65534. If the service runs under that ID, every peer
with an unmapped ID passes the check.

## Use `kelson-auth` without `kelson-http`

Add `kelson-auth = "0.1"` under `[dependencies]`. For HTTP, build a
`LocalGate` from the bound listener and call
`gate.check(peer_addr, &request)` with the actual socket peer and a
`kelson_auth::http::Request<B>`. The gate checks the target before the peer
and headers. It returns the `Destination` or a `Refusal` and leaves the body unread.

For a connected Tokio Unix stream, call `kelson_auth::check_same_user(&stream)?`
and discard the stream on error. Processes with the same effective user ID
pass this check, even if they belong to different applications.
