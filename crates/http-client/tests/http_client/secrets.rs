//! Checks where secrets must not appear.

use std::{error::Error as _, iter, sync::Arc, time::Duration};

use kelson_error::{CodedError, Kind};
use kelson_http_client::{
    Attempt, Auth, BoxError, Error, HttpClient, OAuth2, Resend, SendHandler, Token, TokenSource,
    reqwest::{self, Response, redirect::Policy},
};
use tokio::time::{Instant, pause};

use crate::support::{MemoryStore, Reply, Server, secret, token};

const SECRET: &str = "hunter2";

#[derive(Default)]
struct Redirects {
    responses: Vec<u16>,
    called: bool,
}

impl SendHandler for Redirects {
    fn on_response(&mut self, number: usize, response: &Response) {
        assert_eq!(number, 1);
        self.responses.push(response.status().as_u16());
    }

    fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
        assert!(!self.called);
        self.called = true;
        assert_eq!(attempt.wait(), None);
        Some(Duration::ZERO)
    }
}

fn chain(error: &Error) -> String {
    let causes = iter::successors(error.source(), |&error| error.source());
    causes.fold(format!("{error} {error:?}"), |text, cause| {
        format!("{text} {cause} {cause:?}")
    })
}

#[tokio::test]
async fn a_redirect_is_returned_and_not_followed() {
    let other = Server::start(|_, _| Reply::new(200)).await;
    let target = format!("{}/file", other.url);
    let api = Server::start(move |request, _| {
        let status = request.path[1..].parse().unwrap();
        Reply::new(status).header("location", &target)
    })
    .await;
    let client = HttpClient::new(&api.url, Auth::header("x-api-key", secret(SECRET))).unwrap();
    for status in [301, 302, 303, 307, 308] {
        let request = client.post(format!("/{status}")).body("one");
        let mut handler = Redirects::default();
        let response = request
            .send_with_handler(&mut handler)
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(handler.responses, [status]);
        assert!(!handler.called);
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers()["location"],
            format!("{}/file", other.url)
        );
    }
    assert_eq!((api.count(), other.count()), (5, 0));
}

// The response to the final GET says nothing about the first POST.
#[tokio::test]
async fn a_request_is_not_sent_again_once_it_was_redirected() {
    for status in [401, 429, 503] {
        let api = Server::start(move |request, _| match &*request.path {
            "/order" => Reply::new(303).header("location", "/result?sig=hunter2"),
            _ => Reply::new(status).header("retry-after", 0),
        })
        .await;
        let source = TokenSource::builder(|_| async { Ok(Token::new(secret("t"))) }).build();
        // The redirect policy applies after all transport settings.
        let client = HttpClient::builder(&api.url, source)
            .follow_redirects(Policy::limited(3))
            .configure(|http| http.redirect(Policy::none()))
            .configure(|http| http.timeout(Duration::from_secs(20)))
            .build()
            .unwrap();
        let request = client.post("/order").resend(Resend::EvenIfProcessed);
        let mut handler = Redirects::default();
        let response = request.send_with_handler(&mut handler).await.unwrap();
        assert_eq!(handler.responses, [status]);
        assert!(handler.called);
        assert_eq!(response.status(), status);
        let methods: Vec<_> = api.received().into_iter().map(|r| r.method).collect();
        assert_eq!(methods, ["POST", "GET"]);
        assert_eq!(api.received()[1].header("referer"), None);
    }
}

#[tokio::test]
async fn debug_output_hides_secrets() {
    let key = || secret(SECRET);
    let oauth = OAuth2::new("http://127.0.0.1", "app").client_secret(key());
    let tokens = oauth.signed_in(MemoryStore::with(&token(SECRET, SECRET)));
    let text = format!("{oauth:?} {tokens:?}");
    let source = tokens.build();
    let builder = HttpClient::builder("http://127.0.0.1/hunter2", source.clone())
        .secret_header("x-app-key", key());
    let text = format!("{text} {source:?} {builder:?}");
    let client = builder.build().unwrap();
    let request = client.get("/").header("x-other", SECRET);
    let auth = Auth::header("x-api-key", key());
    let token = source.token().await.unwrap();
    let sign_in = oauth.sign_in("http://127.0.0.1").unwrap();
    let text = format!("{text} {client:?} {request:?} {auth:?} {token:?} {sign_in:?}");
    assert!(!text.contains(SECRET), "{text}");
}

#[tokio::test]
async fn an_attempt_hides_the_url_headers_and_body_in_debug_output() {
    let api = Server::start(|_, _| Reply::new(400).header("x-secret", SECRET).body(SECRET)).await;
    let client = HttpClient::new(&api.url, Auth::none()).unwrap();
    let mut debug = String::new();
    client
        .post("/private")
        .query(&[("key", SECRET)])
        .send_with(|attempt| {
            assert_eq!(attempt.headers().unwrap()["x-secret"], SECRET);
            assert_eq!(attempt.body().unwrap(), SECRET.as_bytes());
            debug = format!("{attempt:?}");
            None
        })
        .await
        .unwrap();
    let bytes = format!("{:?}", SECRET.as_bytes());
    assert!(!debug.is_empty());
    for hidden in [SECRET, "/private", &bytes] {
        assert!(!debug.contains(hidden), "{debug}");
    }
}

#[tokio::test]
async fn a_status_error_hides_the_user_and_password_in_the_url() {
    let api = Server::start(|_, _| Reply::new(404)).await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .before_send(|request| {
            request.url_mut().set_username("private-user").unwrap();
            request.url_mut().set_password(Some(SECRET)).unwrap();
            Ok(())
        })
        .build()
        .unwrap();
    let response = client.get("/").send().await.unwrap();
    let error = Error::from(response.error_for_status().unwrap_err());
    let text = chain(&error);
    assert!(
        !text.contains("private-user") && !text.contains(SECRET),
        "{text}"
    );
    assert!(text.contains(&api.url), "{text}");
}

#[tokio::test]
async fn an_error_after_send_is_classified_and_hides_the_url() {
    async fn read(client: &HttpClient, path: &str) -> Result<Vec<u8>, Error> {
        let response = client.get(path).query(&[("key", SECRET)]).send().await?;
        Ok(response.error_for_status()?.json().await?)
    }

    let api = Server::start(|request, _| {
        let path = request.path.split('?').next().unwrap();
        match path {
            "/busy" => Reply::new(503).header("retry-after", 60),
            "/missing" => Reply::new(404),
            "/cut" => Reply {
                cut: true,
                ..Reply::json("[1, 2, 3, 4]")
            },
            "/gone" => Reply::default(),
            "/shape" => Reply::json(r#"{"a": 1}"#),
            _ => Reply::json("[1]"),
        }
    })
    .await;
    let client = HttpClient::builder(&api.url, Auth::bearer(secret(SECRET)))
        .max_retries(0)
        .build()
        .unwrap();

    assert_eq!(read(&client, "/ok").await.unwrap(), [1]);
    for (path, transient) in [
        ("/busy", true),
        ("/missing", false),
        ("/cut", true),
        ("/gone", true),
        ("/shape", false),
    ] {
        let error = read(&client, path).await.unwrap_err();
        assert_eq!(error.is_transient(), transient, "{path}: {error:?}");
        let text = chain(&error);
        assert!(!text.contains(SECRET) && !text.contains(path), "{text}");
        assert!(text.contains(&api.url), "{text}");

        let Error::Request(cause) = &error else {
            panic!("{error:?}")
        };
        let kinds = (cause.is_status(), cause.is_decode(), cause.is_connect());
        let expected = match path {
            "/busy" | "/missing" => (true, false, false),
            "/cut" | "/shape" => (false, true, false),
            _ => (false, false, false),
        };
        assert_eq!(kinds, expected, "{path}");

        let kind = if transient {
            Kind::Unavailable
        } else {
            Kind::Internal
        };
        assert_eq!(CodedError::kind(&error), kind);
        assert_eq!(kelson_error::Error::from(error).kind(), kind);
    }
}

#[tokio::test]
async fn a_response_that_takes_too_long_is_transient() {
    let api = Server::start(|_, _| Reply {
        cut: true,
        stall: Duration::from_secs(60),
        ..Reply::json("[1, 2, 3, 4]")
    })
    .await;
    let client = HttpClient::new(&api.url, Auth::bearer(secret("key"))).unwrap();
    let request = client.get("/").timeout(Duration::from_secs(10));
    let response = request.send().await.unwrap();
    pause();
    let start = Instant::now();
    let error = Error::from(response.text().await.unwrap_err());
    // The request deadline fires before the default read timeout.
    assert!(start.elapsed() < Duration::from_secs(30));
    assert!(error.is_transient(), "{error:?}");
    assert!(
        matches!(&error, Error::Request(e) if e.is_timeout() && e.is_decode()),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_error_of_the_function_that_issues_tokens_hides_its_url() {
    let server = Server::start(|_, _| Reply::new(503)).await;
    let url = format!("{}/token?key={SECRET}", server.url);
    let tokens = TokenSource::builder(move |_| {
        let url = url.clone();
        async move {
            let response = reqwest::get(url).await?.error_for_status()?;
            Ok(Token::new(response.text().await?.try_into()?))
        }
    })
    .build();
    let error = tokens.token().await.unwrap_err();
    assert!(error.is_transient(), "{error:?}");
    assert!(!chain(&error).contains(SECRET), "{}", chain(&error));
}

#[tokio::test]
async fn an_issuer_delay_hides_the_url_of_the_token_request() {
    let server = Server::start(|_, _| Reply::new(503)).await;
    let url = format!("{}/token?key={SECRET}", server.url);
    let tokens = TokenSource::builder(move |_| {
        let url = url.clone();
        async move {
            let error = reqwest::get(url).await?.error_for_status().unwrap_err();
            Err(Error::retry_token_after(Duration::from_secs(9), error).into())
        }
    })
    .build();
    let error = tokens.token().await.unwrap_err();
    assert_eq!(error.retry_after(), Some(Duration::from_secs(9)));
    let text = chain(&error);
    assert!(text.contains(&server.url), "{text}");
    assert!(!text.contains(SECRET) && !text.contains("/token"), "{text}");
}

#[tokio::test]
async fn an_error_of_the_application_is_found_among_the_causes() {
    #[derive(Debug, thiserror::Error)]
    #[error("disk full")]
    struct DiskFull;

    #[derive(Debug, thiserror::Error)]
    #[error("cannot issue")]
    struct Wrapped(#[source] Error);

    type Fail = fn() -> BoxError;
    let cases: [(Fail, bool); 5] = [
        (|| DiskFull.into(), false),
        (|| Error::Token(Arc::new(DiskFull)).into(), false),
        (|| Error::SignInRequired(Arc::new(DiskFull)).into(), true),
        (
            || {
                Error::retry_token_after(
                    Duration::from_secs(9),
                    Error::SignInRequired(Arc::new(DiskFull)),
                )
                .into()
            },
            true,
        ),
        (
            || Wrapped(Error::SignInRequired(Arc::new(DiskFull))).into(),
            true,
        ),
    ];
    for (fail, needs_user) in cases {
        let tokens = TokenSource::builder(move |_| async move { Err(fail()) }).build();
        // The second failure is the one that requests share.
        for _ in 0..2 {
            let error = tokens.token().await.unwrap_err();
            let found = iter::successors(error.source(), |&error| error.source())
                .any(|cause| cause.is::<DiskFull>());
            assert!(found, "{error:?}");
            let cause = match &error {
                Error::SignInRequired(cause) if needs_user => cause,
                Error::Token(cause) if !needs_user => cause,
                _ => panic!("{error:?}"),
            };
            assert!(cause.is::<DiskFull>() || cause.is::<Wrapped>(), "{error:?}");
        }
    }
}

#[test]
fn a_saved_token_is_read_back_and_a_broken_one_is_not_quoted() {
    let saved = r#"{"access_token":"a","refresh_token":"r","expires_at":1700000000,"new":1}"#;
    let token = Token::from_json(saved).unwrap();
    let json: serde_json::Value = serde_json::from_str(&token.expose_json()).unwrap();
    assert_eq!(json["access_token"], "a");
    assert_eq!(json["refresh_token"], "r");
    assert_eq!(json["expires_at"], 1_700_000_000);
    for broken in [
        "hunter2",
        r#"{"access_token":["hunter2"]}"#,
        r#"{"access_token":""}"#,
        // An out-of-range timestamp must not mean "never".
        r#"{"access_token":"hunter2","expires_at":18446744073709551615}"#,
    ] {
        let error = Token::from_json(broken).unwrap_err();
        assert!(!chain(&error).contains(SECRET), "{}", chain(&error));
    }
}
