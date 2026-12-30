# kelson-http-client

Use one `HttpClient` per API on Tokio. Clones share connections, credentials and
rate limits. Each request returns a `reqwest::Response`, so you can check the
status before reading JSON, text, bytes or a stream of events.

```toml
[dependencies]
kelson-http-client = "0.1"
tokio = { version = "1", features = ["macros", "rt"] }
```

## Fixed token

```rust,no_run
use kelson_http_client::{Auth, Error, HttpClient, SecretString};

async fn orders(token: SecretString) -> Result<String, Error> {
    let shop = HttpClient::new("https://api.example.com/v1", Auth::bearer(token))?;
    let response = shop.get("/orders").query(&[("status", "open")]).send().await?;
    Ok(response.error_for_status()?.text().await?)
}
```

This calls `/v1/orders`. A full URL must have the same scheme, host and port
as the API. The client returns redirects by default. Check for 3xx separately
because `error_for_status()` rejects only 4xx and 5xx.

Use `Auth::basic` for a user name and optional password, `Auth::header` for an
API key or `Auth::none()` for a public API. Set extra headers on the client
with `header` or `secret_header`. A request header takes precedence over a client
header, and the credential takes precedence over both. Secret headers carry UTF-8 bytes.
Use `HttpClientBuilder::before_send` to sign each attempt or add an API key to the query.

## Issue tokens with a function

For an API that issues a token as plain text, use a separate client to fetch
it. The function receives the previous token, if any. Return
`Error::retry_token_after(delay, cause)` to keep the source from contacting
the issuer again during a longer pause. If the cause requires a sign-in,
the source returns `Error::SignInRequired` and ignores the delay.

```rust,no_run
use kelson_http_client::{Auth, Error, HttpClient, SecretString, Token, TokenSource};

fn shop(key: SecretString) -> Result<HttpClient, Error> {
    let issuer = HttpClient::new("https://auth.example.com", Auth::header("x-api-key", key))?;
    let tokens = TokenSource::builder(move |_| {
        let request = issuer.post("/token");
        async move {
            let response = request.send().await?.error_for_status()?;
            Ok(Token::new(response.text().await?.try_into()?))
        }
    }).build();
    HttpClient::new("https://api.example.com", tokens)
}
```

The first request gets a token. Concurrent requests share one renewal.
Set `Token::expires_at` to renew up to 30 seconds early, or leave it unset
to use the token until a 401. Pass the source directly for Bearer authentication
or use `Auth::token_header` to send the token in another header. Outside HTTP,
call `tokens.token().await?` and call `reject()` on that token if refused.

## OAuth 2.0 sign-in

Create one source and one `TokenStore` per account. Open `SignIn::url` in the
browser and keep `SignIn::secret` in the initiating session for one use.
Pass the original query after `?` to the callback. The library checks the
state and exchanges the authorization code using PKCE.

```rust,no_run
use kelson_http_client::{Error, OAuth2, SecretString, SignIn, TokenSource, TokenStore};

fn start(store: impl TokenStore) -> Result<(OAuth2, TokenSource, SignIn), Error> {
    let oauth = OAuth2::new("https://auth.example.com/token", "calendar")
        .redirect_uri("http://localhost:8080/callback");
    let tokens = oauth.signed_in(store).build();
    let login = oauth.sign_in("https://auth.example.com/authorize")?;
    Ok((oauth, tokens, login))
}

async fn callback(
    oauth: &OAuth2, tokens: &TokenSource, secret: SecretString, query: &str,
) -> Result<(), Error> {
    let token = oauth.finish_sign_in(&secret, query).await?;
    tokens.replace(token).await
}
```

Pass `tokens.clone()` to `HttpClient::new`. On `Error::SignInRequired`, start a
new sign-in. Call `tokens.clear().await?` to sign out locally. If you get
`Error::SignInChanged`, sending again would use the current account.

For a service account, use `oauth.client_credentials().build()`. To start
with a refresh token, use `oauth.refresh_token(token)` and attach a store if
the server rotates it. `Token::expose_json()` includes plaintext secrets.
Protect the stored data and implement `TokenStore::lock` if processes share it.

## Requests and retries

- POST and other unsafe methods use `Resend::IfNotProcessed`. They retry
  failed connection attempts and can renew a token once after a 401.
- `GET`, `HEAD`, `OPTIONS`, `TRACE` and `QUERY` use `Resend::EvenIfProcessed`.
  They also retry on 429, 502, 503, 504 or a disconnect before the response.
- The defaults allow two retries plus one token renewal. The client stops
  if the next delay would bring the total above `max_retry_wait` (30 seconds)
  or `Retry-After` is repeated or malformed. Use `retry_after(response.headers())`
  before converting the status to an error.
- Use `send_with` to decide from the status, headers, error body or transport
  error. Returning `attempt.wait()` keeps the default decision. An explicit
  delay overrides the retry limits and may repeat work. See the
  [generation example](../../docs/guides/http/client.md#retry-a-generation-request).
- Use `send_with_handler` to record each attempt and the server's status.
- Use `.resend(Resend::Never)` for orders. A body that cannot be copied
  also goes out once. A different final URL prevents retries.
- Share a `RateLimit` across clients or add limits to individual requests.
  After a wait, the client prefers the source's current token and falls back
  to the token it holds if still valid. Three expirations in a row end the
  attempt with `Error::Token`. Each attempt counts against every applicable limit.
  To include waits for tokens, rate limits and retries in a deadline, wrap
  `send()` in `tokio::time::timeout`.

## Response bodies and events

`max_response_bytes` limits bytes as you read them. The default is unlimited.
For APIs that report errors inside a successful response, `status_from_body`
buffers the body and sets the status used for retries and returned to you.
Return 401 only if the server refused the token without processing the request.
If `status_from_body`, `send_with` or `send_with_handler` stops reading an error
body after five seconds, read it promptly because `read_timeout` keeps running.

`max_response_bytes` and `status_from_body` skip `text/event-stream`.
Check the status, then use
`SseStream::new(response, max_event_bytes)` and call `recv().await?` for
each event. Use `SseDecoder` for bytes from another source. The application
decides when to reconnect and which `Last-Event-ID` to send.

## TLS and connections

The default `tls` feature uses rustls, aws-lc-rs and system certificates.
For your own provider, disable default features and enable `rustls`. Install
a default provider or pass a `rustls::ClientConfig` through `configure` and
a configured client to `OAuth2::reqwest`. With both features off, the built-in
client supports HTTP only.

HTTP/1.1 is the default. Enable the `http2` feature to negotiate HTTP/2
over TLS. Cargo combines features, so other reqwest clients in the same
build can also negotiate HTTP/2, and `kelson-http` accepts cleartext HTTP/2.
If another dependency enables `reqwest/http2`, the same applies. To keep
one client on HTTP/1.1, use `.configure(|http| http.http1_only())`.

Use `configure` to change the 10-second connection timeout or the 30-second
limit on each read. Time spent processing events between calls to `recv`
does not count. Enable redirects only with `follow_redirects`. Once a
server answers with a redirect, only `EvenIfProcessed` permits a retry, even
if the next connection fails or the redirect leads back to the original URL.

If you supply a `reqwest::Client`, its own settings apply. Disable redirects
and automatic retries on that client to keep credentials on the intended host
and let `Resend` control retries.

## Documentation

- [API documentation](https://docs.rs/kelson-http-client)
- [HTTP client guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/http/client.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
