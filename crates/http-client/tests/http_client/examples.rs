//! Compiles the HTTP client guide and exercises its examples against local servers.

#![expect(dead_code, reason = "some examples need a live API")]
#![expect(clippy::print_stdout, reason = "the guide shows a command-line app")]

use std::{
    env,
    fs::TryLockError,
    path::Path,
    time::{Duration, Instant, SystemTime},
};

use kelson_error::CodedError;
use kelson_fs::{LockMode, PrivateDir, create_private_dir_all};
use kelson_http_client::{
    Auth, BoxError, Error, HttpClient, HttpClientBuilder, OAuth2, RateLimit, Resend, SecretString,
    SendHandler, SseStream, Token, TokenSource, TokenSourceBuilder, TokenStore,
    http::{HeaderMap, HeaderValue, StatusCode},
    reqwest::{Request, Response},
    retry_after,
};
use kelson_time::testkit::FakeClock;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::support::{Reply, Server, secret, token};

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

async fn place(shop: &HttpClient, order: &Value) -> Result<Value, Error> {
    let request = shop.post("/orders").json(order).resend(Resend::Never);
    let response = request.send().await?;

    Ok(response.error_for_status()?.json().await?)
}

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

fn reports(client_secret: SecretString) -> Result<HttpClient, Error> {
    let oauth = OAuth2::new("https://auth.example.com/token", "report-worker")
        .client_secret(client_secret)
        .parameter("scope", "orders.read");

    HttpClient::new(
        "https://api.example.com/v1",
        oauth.client_credentials().build(),
    )
}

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

// Two sources use one file, as two processes do.
#[tokio::test]
async fn the_example_keeps_a_token_in_a_file() {
    let server = Server::start(|_, _| {
        Reply::json(r#"{"access_token":"a2","refresh_token":"r2","expires_in":3600}"#)
            .delay(Duration::from_millis(50))
    })
    .await;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("account");
    Calendar::new(&path).unwrap();
    let oauth = OAuth2::new(&server.url, "app");
    let source = || {
        oauth
            .signed_in(TokenFile(PrivateDir::open(&path).unwrap()))
            .build()
    };
    let error = source().token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");

    let mut old = token("a1", "r1");
    old.expires_at = Some(SystemTime::UNIX_EPOCH);
    source().replace(old).await.unwrap();
    let (one, two) = (source(), source());
    let (first, second) = tokio::join!(one.token(), two.token());
    for token in [first, second] {
        assert_eq!(token.unwrap().access_token.expose_secret(), "a2");
    }
    assert_eq!(server.count(), 1);

    one.clear().await.unwrap();
    one.clear().await.unwrap();
    assert!(matches!(
        source().token().await,
        Err(Error::SignInRequired(_))
    ));
}

#[tokio::test]
async fn a_query_of_the_broker_needs_no_loop_of_its_own() {
    let failure = |code: &str| Reply::json(json!({"error": code}));
    let api = Server::start(move |request, number| {
        let reply = match (&*request.path, number) {
            ("/token", _) => return Reply::json(json!({"token": "t", "lifetime": 3600})),
            (_, 2) => failure("rate_limit"),
            (_, 3) => failure("expired_token"),
            (_, 5) => Reply::new(503),
            ("/orders", _) => failure("expired_token"),
            _ => Reply::json(json!({"price": 7})),
        };
        reply.header("retry-after", 0)
    })
    .await;
    let broker = broker(&api.url, secret("key")).unwrap();
    let start = Instant::now();
    let response = quote(&broker, &[], "ABC").await.unwrap();
    let answer: Value = response.json().await.unwrap();
    assert_eq!(answer["price"], 7);
    let paths: Vec<_> = api.received().into_iter().map(|r| r.path).collect();
    let (token, query) = ("/token", "/quote");
    assert_eq!(paths, [token, query, query, token, query, query]);

    // Six starts, including token requests, leave five gaps of 220 ms.
    assert!(start.elapsed() >= Duration::from_millis(1100));

    // A refusal in the body must not cause a second order.
    let failure = place(&broker, &json!({"symbol": "ABC"})).await.unwrap_err();
    assert!(matches!(failure, Error::Request(e) if e.status() == Some(StatusCode::UNAUTHORIZED)));
    assert_eq!(api.count(), 7);
}

#[tokio::test]
async fn the_issuer_remembers_retry_after_beyond_the_failure_pause() {
    let server = Server::start(|_, _| Reply::new(429).header("retry-after", 120)).await;
    let issuer = HttpClient::new(&server.url, Auth::none()).unwrap();
    let clock = FakeClock::new();
    let tokens = issue_with(issuer, secret("key"))
        .clock(clock.clone())
        .build();

    let error = tokens.token().await.unwrap_err();
    assert!(error.is_transient());
    assert_eq!(error.retry_after(), Some(Duration::from_secs(120)));
    clock.advance(Duration::from_secs(2)).unwrap();
    assert!(tokens.token().await.unwrap_err().is_transient());
    assert_eq!(server.count(), 1);
    clock.advance(Duration::from_secs(118)).unwrap();
    tokens.token().await.unwrap_err();
    assert_eq!(server.count(), 2);
}

#[tokio::test]
async fn a_broken_feed_resumes_at_the_last_complete_event() {
    let server = Server::start(|_, number| {
        let reply = Reply::new(200).header("content-type", "text/event-stream");
        if number == 1 {
            let start = "id: 4\nretry: 0\n\ndata: a\n\nid: 5\ndata: partial";
            Reply {
                cut: true,
                ..reply.body(start.repeat(2))
            }
        } else {
            reply.body("data: b\n\n")
        }
    })
    .await;
    let api = HttpClient::new(&server.url, Auth::none()).unwrap();
    let mut seen = Vec::new();
    updates(&api, |data| seen.push(data.to_owned()))
        .await
        .unwrap();

    assert_eq!(seen, ["a", "b"]);
    let received = server.received();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0].header("last-event-id"), None);
    assert_eq!(received[1].header("last-event-id"), Some("4"));
}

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

#[tokio::test]
async fn generation_retries_only_when_the_queue_refused_the_work() {
    let api = Server::start(|_, n| match n {
        1 => Reply::new(429).header("retry-after", 0).body("queue_full"),
        2 => Reply::new(200)
            .header("content-type", "text/event-stream")
            .body("data: hello\n\n"),
        _ => Reply::new(429).header("retry-after", 0).body("quota"),
    })
    .await;
    generate(&api.url, secret("key"), "hello").await.unwrap();
    assert_eq!(api.count(), 2);
    generate(&api.url, secret("key"), "again")
        .await
        .unwrap_err();
    assert_eq!(api.count(), 3);
}
