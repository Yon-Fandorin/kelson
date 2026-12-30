# Call an HTTP API

[All guides](../README.md)

Use `kelson-http-client` from a Tokio task. Add these lines under
`[dependencies]` in `Cargo.toml`. Only the file store needs `kelson-fs`.

```toml
kelson-http-client = "0.1"
kelson-fs = "0.1"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tokio = { version = "1", features = ["macros", "rt", "sync", "time"] }
```

HTTP/1.1 is the default. Set `features = ["http2"]` on
`kelson-http-client` to negotiate HTTP/2 over TLS.
Cargo combines features, so other reqwest clients in the same
build can also negotiate HTTP/2, and `kelson-http` accepts cleartext HTTP/2.
If another dependency enables `reqwest/http2`, the same applies. To keep
one client on HTTP/1.1, use `.configure(|http| http.http1_only())`.

## Send a fixed key or token

Pass a fixed bearer token as a `SecretString`. If the API expects a key
in its own header, use `Auth::header("x-api-key", key)`. For a public API,
use `Auth::none()`. To run the example, replace the example URL with
your API's base URL and set `API_TOKEN`. Later examples reuse these imports.

```rust
use std::env;
use kelson_http_client::{Auth, BoxError, Error, HttpClient, SecretString};
use serde_json::Value;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), BoxError> {
    let token = env::var("API_TOKEN")?.try_into()?;
    let orders = open_orders(token).await?;
    println!("{} open orders", orders.len());

    Ok(())
}

async fn open_orders(token: SecretString) -> Result<Vec<Value>, Error> {
    let auth = Auth::bearer(token);
    let shop = HttpClient::new("https://api.example.com/v1", auth)?;
    let response = shop
        .get("/orders")
        .query(&[("status", "open")])
        .send()
        .await?;

    Ok(response.error_for_status()?.json().await?)
}
```

This sends a GET to `/v1/orders?status=open`. A full URL must have the same
scheme, host and port as the API. Keep the client for later calls. Clones
share connections, tokens and rate limits.

`send` returns a `reqwest::Response` even for an error status.
`error_for_status` turns 4xx and 5xx responses into errors. The client
returns redirects without following them, so check for 3xx separately if
your API uses them.

## Send an order once

POST uses `Resend::IfNotProcessed`. It retries connection failures.
With a `TokenSource`, it also allows one retry with a new token after a 401.
A disconnect after sending the request could mean the server processed it.
Use `Resend::Never` for an order that must go out at most once.

```rust
use kelson_http_client::Resend;

async fn place(shop: &HttpClient, order: &Value) -> Result<Value, Error> {
    let request = shop.post("/orders").json(order).resend(Resend::Never);
    let response = request.send().await?;

    Ok(response.error_for_status()?.json().await?)
}
```

If the connection breaks after the server accepts the order, you can lose
the receipt. Look up the order by its client ID before deciding what to
do. Even `error.is_transient()` can be true in this case. With `Resend::Never`,
a 401 from the request's original origin still tells the `TokenSource`
to renew the token on the next request.

GET and other safe methods use `Resend::EvenIfProcessed`. They also retry
after a 429, 502, 503 or 504, a failed connection or a disconnect before
the response. By default, the client allows two such retries. With a
`TokenSource`, it allows one extra attempt after a 401, for up to four
attempts in total. A streaming request body that cannot be copied goes
out once.

The default `max_retry_wait` is 30 seconds for all retry delays combined.
The client returns the last result if the next delay would exceed the
limit or `Retry-After` is repeated or malformed. Read `retry_after(response.headers())`
before reading the body, which fails if the connection breaks, and before
calling `error_for_status`. Dates use system time here and the client's
clock in `Attempt::wait`.

Use `follow_redirects` to enable redirects. A failed initial connection
still qualifies for a retry. Once a server answers with a redirect, only
`EvenIfProcessed` allows a retry, even if the next connection fails or
the redirect leads back to the original URL. With `IfNotProcessed`,
`send_with` still calls your function but ignores its delay in that case.
A different final URL always stops retries. Keep redirects and retries off in
`configure` and in a supplied reqwest client. Otherwise reqwest can send
an operation twice even with `Never`.

## Sign each attempt

Use `HttpClientBuilder::before_send` to sign a request or add a query
parameter. The functions run synchronously in registration order after
the client adds the token and counts the attempt against its limits.
Retries start from a copy made before these changes.

This example signs a GET with no body using an empty slice. It rejects
streaming bodies. Set any headers you sign explicitly with `header`.
The function cannot see headers the transport adds later, such as
`Host`, the default `User-Agent` and `Accept`, or `default_headers` set
through `configure`.

```rust
use kelson_http_client::{HttpClientBuilder, http::HeaderValue, reqwest::Request};

fn signed(
    client: HttpClientBuilder,
    sign: fn(&Request, &[u8]) -> Result<HeaderValue, BoxError>,
) -> HttpClientBuilder {
    client.before_send(move |request| {
        let bytes: &[u8] = match request.body() {
            None => &[],
            Some(body) => body.as_bytes().ok_or("cannot sign a streaming body")?,
        };
        let mut signature = sign(request, bytes)?;
        signature.set_sensitive(true);
        request.headers_mut().insert("x-signature", signature);
        Ok(())
    })
}
```

Changing the scheme, host or port stops the attempt with `Error::Setup`.
A function that returns an error stops it with `Error::BeforeSend`.
Use `TokenSource` to fetch credentials asynchronously. These functions
do not run on `OAuth2` token requests.

## Get a token for the application

Use client credentials for a worker that runs without a user.

```rust
use kelson_http_client::OAuth2;

fn reports(client_secret: SecretString) -> Result<HttpClient, Error> {
    let oauth = OAuth2::new("https://auth.example.com/token", "report-worker")
        .client_secret(client_secret)
        .parameter("scope", "orders.read");

    HttpClient::new(
        "https://api.example.com/v1",
        oauth.client_credentials().build(),
    )
}
```

The first request gets a token. Concurrent requests share one renewal.
If the server requires the client secret in the form, add
`.credentials_in_body()`. For a refresh token from your settings, use
`oauth.refresh_token(secret)` and add a store if the server rotates it.

## Keep a user signed in

Create one token source and one store per account. This store saves
plaintext JSON in a [private directory](../service/files.md). The lock
file stays in place when a write replaces `token.json`. Implement `lock`
when several processes or sources can use the same store.

```rust
use std::{fs::TryLockError, time::Duration};
use kelson_fs::{LockMode, PrivateDir};
use kelson_http_client::{Token, TokenSource, TokenStore};
use tokio::time::sleep;

struct TokenFile(PrivateDir);

impl TokenStore for TokenFile {
    async fn load(&self) -> Result<Option<Token>, BoxError> {
        let Some(bytes) = self.0.read_private_if_exists("token.json", 64 * 1024)? else {
            return Ok(None);
        };

        Ok(Some(Token::from_json(str::from_utf8(&bytes)?)?))
    }

    async fn save(&self, token: Option<&Token>) -> Result<(), BoxError> {
        if let Some(token) = token {
            self.0.write_private("token.json", token.expose_json())?;
        } else {
            self.0.remove_file_if_exists("token.json")?;
        }

        Ok(())
    }

    async fn lock(&self) -> Result<impl Send + 'static, BoxError> {
        loop {
            match self.0.try_lock("token.lock", LockMode::Exclusive) {
                Err(TryLockError::WouldBlock) => sleep(Duration::from_millis(50)).await,
                result => return Ok(result?),
            }
        }
    }
}
```

These small file operations block the calling thread. If you move writes
to another task, make the next read or write wait for it even if the
caller stopped waiting. Otherwise a late save can undo a sign-out.

Pass the account directory path to `Calendar::new`. It creates missing
directories and checks the account directory with `PrivateDir::open`.
The first lookup can run before the user signs in.
When it needs a login, your `authorize` function opens the URL in a
browser, waits for the registered callback and returns the raw query
after `?`.

```rust
use std::path::Path;
use kelson_fs::create_private_dir_all;

struct Calendar {
    oauth: OAuth2,
    tokens: TokenSource,
    api: HttpClient,
}

impl Calendar {
    fn new(path: &Path) -> Result<Self, BoxError> {
        create_private_dir_all(path)?;
        let directory = PrivateDir::open(path)?;
        let oauth = OAuth2::new("https://auth.example.com/token", "calendar")
            .redirect_uri("http://127.0.0.1:8080/callback")
            .parameter("scope", "calendar.read");
        let tokens = oauth.signed_in(TokenFile(directory)).build();
        let api = HttpClient::new("https://api.example.com/calendar", tokens.clone())?;

        Ok(Self { oauth, tokens, api })
    }

    async fn events(
        &self,
        authorize: impl AsyncFnOnce(&str) -> Result<String, BoxError>,
    ) -> Result<Vec<Value>, BoxError> {
        let response = match self.api.get("/events").send().await {
            Err(Error::SignInRequired(_)) => {
                let login = self.oauth.sign_in("https://auth.example.com/authorize")?;
                let query = authorize(&login.url).await?;
                let token = self.oauth.finish_sign_in(&login.secret, &query).await?;
                self.tokens.replace(token).await?;
                self.api.get("/events").send().await?
            },
            result => result?,
        };

        let response = response.error_for_status().map_err(Error::from)?;

        Ok(response.json().await.map_err(Error::from)?)
    }

    async fn sign_out(&self) -> Result<(), Error> {
        self.tokens.clear().await
    }
}
```

The pending call keeps `login.secret` until the callback. In a web app,
keep it in that user's session and take it out once. Never accept it from
the callback. `finish_sign_in` checks the state and exchanges the code
with the PKCE verifier. `replace` saves the token for subsequent requests.

`clear` removes the local token. Revocation on the server is a separate
operation. If a waiting request returns `Error::SignInChanged`, refresh
the view before sending anything as the current user.

## Write a token issuer

This API takes a JSON key and returns a token and its lifetime in seconds.
Use a separate client without a bearer token to avoid waiting for the
very token you are issuing.

```rust
use std::time::SystemTime;
use kelson_http_client::{TokenSourceBuilder, retry_after};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Issued {
    token: String,
    lifetime: u64,
}

fn issue_with(issuer: HttpClient, key: SecretString) -> TokenSourceBuilder {
    TokenSource::builder(move |_| {
        let request = issuer
            .post("/token")
            .json(&json!({"key": key.expose_secret()}));
        async move {
            let start = SystemTime::now();
            let response = request.send().await?;
            if let Err(error) = response.error_for_status_ref() {
                if let Some(wait) = retry_after(response.headers()) {
                    return Err(Error::retry_token_after(wait, error).into());
                }
                return Err(error.into());
            }

            let issued: Issued = response.json().await?;
            let mut token = Token::new(issued.token.try_into()?);
            token.expires_at = start.checked_add(Duration::from_secs(issued.lifetime));

            Ok(token)
        }
    })
}
```

The source shares an issuance failure for one second or the delay in
`Error::retry_token_after`, whichever is longer. If the cause requires a
sign-in, the source reports `Error::SignInRequired` and ignores the delay.
OAuth 2.0 sources read `Retry-After` automatically.
Even if the refusal body stalls or breaks,
the source keeps the status and delay after at most five seconds of reading.

Waiting for a rate limit counts towards the 30 seconds allowed for renewal.
If the issuer shares a limit with a gap longer than 30 seconds, `token()`
can time out. After a wait the client uses the source's current token if
available without renewal. Otherwise it keeps the token it holds if still
valid, or asks for a new one. Three expirations in a row while waiting
end the attempt with `Error::Token`.

If a token already looks expired when issued, the source assumes clock
skew and uses it until rejected. Return an error from your issuer to
refuse such a token.

## Recognize a refusal in the body

Some APIs answer 200 even when they refuse a request. Map the error code
to the status you want the client and `error_for_status` to see. Return
401 only if the API rejected the token without processing the request.

```rust
use kelson_http_client::{RateLimit, http::{HeaderMap, StatusCode}};

fn broker_status(status: StatusCode, _: &HeaderMap, body: &[u8]) -> StatusCode {
    if !status.is_success() {
        return status;
    }

    let reply: Value = serde_json::from_slice(body).unwrap_or_default();
    match reply["error"].as_str() {
        Some("expired_token") => StatusCode::UNAUTHORIZED,
        Some("rate_limit") => StatusCode::TOO_MANY_REQUESTS,
        Some(_) => StatusCode::BAD_REQUEST,
        None => status,
    }
}

fn broker(base: &str, key: SecretString) -> Result<HttpClient, Error> {
    let spacing = RateLimit::new(1, Duration::from_millis(220));
    let issuer = HttpClient::builder(base, Auth::none())
        .rate_limit(&spacing)
        .build()?;

    HttpClient::builder(base, issue_with(issuer, key).build())
        .rate_limit(&spacing)
        .max_response_bytes(8 * 1024 * 1024)
        .status_from_body(broker_status)
        .build()
}
```

`status_from_body` reads the body into memory and leaves it available to
the caller. This client caps it at 8 MiB. For 4xx and 5xx responses the
function receives an empty slice if the read fails, exceeds the limit or
takes longer than five seconds. The caller can still read the original
body or encounter the read error. If the five seconds elapse, read the
body promptly because `read_timeout` keeps running. Both `status_from_body`
and `max_response_bytes` skip `text/event-stream`.

## Share several rate limits

The issuer and the API client above share one limit. For a server that
requires 200 ms between calls, they leave 220 ms between starts. Allow
some margin because requests can arrive closer together.

Create each limit once and reuse it. Quotes here also share a limit of
three starts in any second and five in any minute. A quote uses POST
but is safe to repeat. Each attempt counts against all three limits.

```rust
use kelson_http_client::reqwest::Response;
use tokio::time::timeout;

async fn quote(api: &HttpClient, limits: &[RateLimit], symbol: &str) -> Result<Response, Error> {
    let mut request = api
        .post("/quote")
        .json(&json!({"symbol": symbol}))
        .resend(Resend::EvenIfProcessed);
    for limit in limits {
        request = request.rate_limit(limit);
    }

    Ok(request.send().await?.error_for_status()?)
}

async fn watch(key: SecretString) -> Result<(), BoxError> {
    let api = broker("https://api.example.com", key)?;
    let limits = [
        RateLimit::new(3, Duration::from_secs(1)),
        RateLimit::new(5, Duration::from_secs(60)),
    ];

    loop {
        let latest = timeout(Duration::from_secs(90), prices(&api, &limits)).await??;
        println!("{latest:?}");
        sleep(Duration::from_secs(30)).await;
    }
}

async fn prices(api: &HttpClient, limits: &[RateLimit]) -> Result<Vec<Value>, Error> {
    let mut prices = Vec::new();
    for symbol in ["ABC", "XYZ"] {
        prices.push(quote(api, limits, symbol).await?.json().await?);
    }

    Ok(prices)
}
```

A quote needs room in all three limits at once. While it waits, other
requests can use the shared limit. If they take turns filling the limits,
a quote can wait indefinitely. Here `tokio::time::timeout` gives each
pair of quotes 90 seconds, including retries and body reads.

Clones share counts within a process. A 429 delays only the request being retried.

## Retry a generation request

Suppose an API charges for each answer. It guarantees that a 429 with
the body `queue_full` means generation never started. Other 429 responses
can mean the account has run out of credit. Retry only the first kind
and tell the user how long the wait will be.

`send_with` calls your function on transport errors and 4xx or 5xx
responses. Return `None` to stop. A delay overrides the built-in limits,
so this example caps both the number of attempts and the total wait.
`read_timeout` allows five minutes for the first response. After the
headers arrive, each call to `recv` has 20 seconds to yield an event.

```rust
use kelson_http_client::SseStream;

async fn generate(base: &str, key: SecretString, prompt: &str) -> Result<(), BoxError> {
    let api = HttpClient::builder(base, Auth::bearer(key))
        .configure(|http| http.read_timeout(Duration::from_secs(300)))
        .build()?;
    let request = api.post("/generate").json(&json!({"prompt": prompt}));
    let response = request
        .send_with(|attempt| {
            let wait = if attempt.status() == Some(StatusCode::TOO_MANY_REQUESTS) {
                if attempt.body()? != b"queue_full" {
                    return None;
                }
                retry_after(attempt.headers()?)?
            } else {
                attempt.wait()?
            };
            if attempt.number() >= 3
                || attempt.waited().checked_add(wait)? > Duration::from_secs(30)
            {
                return None;
            }
            println!("Retrying in {wait:?}");
            Some(wait)
        })
        .await?;

    let mut stream = SseStream::new(response.error_for_status()?, 1024 * 1024);
    while let Some(event) = timeout(Duration::from_secs(20), stream.recv()).await?? {
        if let Some(text) = event.data {
            println!("{text}");
        }
    }
    Ok(())
}
```

The callback sees a complete body up to 64 KiB, even for an error marked
`text/event-stream`. An empty body gives an empty slice. A larger body,
a read failure or a five-second timeout gives `None`. If you stop, you can
still read the response from the start, including any read error.
After a preview timeout, read it promptly because `read_timeout` keeps running.
`send` skips the preview. All three send methods use the status from
`status_from_body` for retry decisions.

## Record each attempt

Pass a `SendHandler` to borrow a log for one request. If you cancel during
a retry delay, the log has no entry for the next attempt. If you cancel
while the client previews an error body, the log already has the status.

```rust
use kelson_http_client::SendHandler;

struct Attempts<'a>(&'a mut Vec<String>);

impl SendHandler for Attempts<'_> {
    fn before_send(&mut self, number: usize, _: &mut Request) -> Result<(), BoxError> {
        self.0.push(format!("Sending attempt {number}"));
        Ok(())
    }

    fn on_response(&mut self, number: usize, response: &Response) {
        self.0
            .push(format!("Attempt {number} received {}", response.status()));
    }
}

async fn orders(shop: &HttpClient, log: &mut Vec<String>) -> Result<Response, Error> {
    shop.get("/orders")
        .send_with_handler(&mut Attempts(log))
        .await
}
```

The handler's `before_send` runs after the client's signing functions.
Their signatures do not cover changes you make here. Keep the request
out of logs because it carries credentials. Returning an error stops the
request with `Error::BeforeSend` before transmission and skips `retry`.

`on_response` sees the server's status, including a 3xx the client returns.
If the client follows redirects, only the final response reaches the handler.
Override `retry` to decide as in `send_with`. It sees the status after
`status_from_body` or a transport failure through `attempt.error()`.

## Read server-sent events

Pass a response to `SseStream` and set a byte limit per event. The client
allows 30 seconds by default for each read, starting when it asks for
the next chunk. Time spent processing an event between calls to `recv`
does not count. For a slower feed, increase `read_timeout` with
`HttpClientBuilder::configure`.

This GET feed supports `Last-Event-ID`. On a broken connection, reconnect
once after the server's suggested delay. A clean end stops the reader.

```rust
async fn updates(api: &HttpClient, mut show: impl FnMut(&str)) -> Result<(), Error> {
    let mut last_id = String::new();
    let mut wait = Duration::from_secs(3);
    let mut reconnected = false;

    loop {
        let mut request = api.get("/updates").header("accept", "text/event-stream");
        if !last_id.is_empty() {
            request = request.header("last-event-id", last_id.as_str());
        }

        let response = request.send().await?.error_for_status()?;
        let mut events = SseStream::new(response, 1024 * 1024);
        loop {
            let event = match events.recv().await {
                Ok(Some(event)) => event,
                Ok(None) => return Ok(()),
                Err(error) if error.is_transient() && !reconnected => break,
                Err(error) => return Err(error),
            };

            if let Some(data) = event.data {
                show(&data);
            }
            if let Some(id) = event.id {
                last_id = id;
            }
            wait = event.retry.unwrap_or(wait);
        }

        sleep(wait).await;
        reconnected = true;
    }
}
```

An event can update `id` or `retry` without carrying data. An empty ID
clears the saved position. Each event contains only its own fields, and
an incomplete final event is discarded. If a POST starts new work,
repeating it can start that work again.

To send events from a service, see [live updates](live-updates.md).
