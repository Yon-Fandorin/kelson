//! Checks the requests to a token endpoint and how its answers are read.

use std::{error::Error as _, time::Duration};

use kelson_error::CodedError;
use kelson_http_client::{Clock, Error, OAuth2};
use kelson_time::testkit::FakeClock;
use tokio::time::timeout;

use crate::support::{Reply, Server, secret};

fn issued() -> Reply {
    Reply::json(r#"{"access_token":"a","refresh_token":"r","expires_in":"3600"}"#)
}

#[tokio::test]
async fn each_grant_sends_its_form() {
    let server = Server::start(|_, _| issued()).await;
    let oauth = OAuth2::new(&server.url, "app:1")
        .client_secret(secret("p w"))
        .parameter("scope", "read")
        .redirect_uri("http://localhost/callback");

    oauth.exchange("code", Some("verifier")).await.unwrap();
    oauth.client_credentials().build().token().await.unwrap();
    oauth
        .refresh_token(secret("r0"))
        .build()
        .token()
        .await
        .unwrap();
    let in_body = oauth.clone().credentials_in_body();
    in_body.client_credentials().build().token().await.unwrap();
    let public = OAuth2::new(&server.url, "cli");
    public.exchange("code", None).await.unwrap();

    let received = server.received();
    let forms: Vec<_> = received
        .iter()
        .map(|request| {
            assert_eq!(request.header("accept"), Some("application/json"));
            let mut form: Vec<_> = request.form().into_iter().collect();
            form.sort();
            let fields = form.iter().map(|(n, v)| format!("{n}={v}"));
            (
                fields.collect::<Vec<_>>().join(" "),
                request.header("authorization").is_some(),
            )
        })
        .collect();
    let expected = [
        (
            "code=code code_verifier=verifier grant_type=authorization_code \
             redirect_uri=http://localhost/callback scope=read",
            true,
        ),
        ("grant_type=client_credentials scope=read", true),
        ("grant_type=refresh_token refresh_token=r0 scope=read", true),
        (
            "client_id=app:1 client_secret=p w grant_type=client_credentials scope=read",
            false,
        ),
        (
            "client_id=cli code=code grant_type=authorization_code",
            false,
        ),
    ];
    for (sent, (form, has_header)) in forms.iter().zip(expected) {
        assert_eq!((&*sent.0, sent.1), (form, has_header));
    }
    assert_eq!(forms.len(), expected.len());
    // Basic authentication encodes the pair "app%3A1:p+w".
    let basic = received[0].header("authorization");
    assert_eq!(basic, Some("Basic YXBwJTNBMTpwK3c="));
}

#[tokio::test]
async fn the_token_lifetime_includes_the_wait_for_the_response() {
    let clock = FakeClock::new();
    let asked_at = clock.wall_time();
    let server_clock = clock.clone();
    let server = Server::start(move |_, _| {
        server_clock.advance(Duration::from_secs(5)).unwrap();
        issued()
    })
    .await;
    let oauth = OAuth2::new(&server.url, "app").clock(clock);
    let token = oauth.exchange("code", None).await.unwrap();
    assert_eq!(token.expires_at, Some(asked_at + Duration::from_secs(3600)));
}

#[tokio::test]
async fn a_refresh_token_is_reused_until_the_server_replaces_it() {
    let server = Server::start(|_, _| Reply::json(r#"{"access_token":"a"}"#)).await;
    let tokens = OAuth2::new(&server.url, "app")
        .refresh_token(secret("original"))
        .build();
    tokens.token().await.unwrap().reject();
    tokens.token().await.unwrap();
    assert_eq!(server.received()[1].form()["refresh_token"], "original");
}

#[tokio::test]
async fn invalid_grant_for_client_credentials_is_a_token_error() {
    let server = Server::start(|_, _| Reply::new(400).body(r#"{"error":"invalid_grant"}"#)).await;
    let tokens = OAuth2::new(&server.url, "app").client_credentials().build();
    let error = tokens.token().await.unwrap_err();
    assert!(matches!(error, Error::Token(_)), "{error:?}");
}

#[tokio::test]
async fn answers_that_differ_from_the_standard_are_read() {
    for (status, body, sign_in, transient) in [
        (
            400,
            r#"{"error":"invalid_grant","error_description":"expired"}"#,
            true,
            false,
        ),
        // GitHub and Slack answer 200.
        (200, r#"{"error":"bad_refresh_token"}"#, true, false),
        (
            200,
            r#"{"ok":false,"error":"invalid_refresh_token"}"#,
            true,
            false,
        ),
        (200, r#"{"access_token":"a","error":"other"}"#, false, false),
        (401, r#"{"error":"invalid_client"}"#, false, false),
        (400, r#"{"error":{"code":1}}"#, false, false),
        (200, "access_token=a", false, false),
        (200, "{}", false, false),
        (503, "down", false, true),
        (429, "", false, true),
        (302, "", false, false),
    ] {
        let server =
            Server::start(move |_, _| Reply::new(status).body(body).header("retry-after", 7)).await;
        let tokens = OAuth2::new(&server.url, "app").refresh_token(secret("r"));
        let error = tokens.build().token().await.unwrap_err();
        assert_eq!(
            matches!(error, Error::SignInRequired(_)),
            sign_in,
            "{body}: {error:?}"
        );
        assert_eq!(error.is_transient(), transient, "{body}: {error:?}");
        let wait = (!sign_in).then(|| Duration::from_secs(7));
        assert_eq!(CodedError::retry_after(&error), wait, "{body}: {error:?}");
        assert_eq!(server.count(), 1);
    }
}

#[tokio::test]
async fn only_the_causes_have_the_description() {
    let description = format!("AADSTS700082 {} Trace ID: 1234", "x".repeat(300));
    let body = format!(r#"{{"error":"invalid_grant","error_description":"{description}"}}"#);
    let server = Server::start(move |_, _| Reply::new(400).body(&body)).await;
    let error = OAuth2::new(&server.url, "app")
        .exchange("code", None)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
    let cause = error.source().unwrap();
    assert!(!format!("{error} {cause}").contains("AADSTS"), "{cause}");
    assert_eq!(cause.source().unwrap().to_string(), description);
}

#[tokio::test]
async fn a_wait_asked_by_the_token_server_is_kept() {
    let clock = FakeClock::new();
    let server = Server::start(|_, _| Reply::new(429).header("retry-after", 7)).await;
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock.clone())
        .client_credentials()
        .build();
    for (step, sent) in [(0, 1), (6, 1), (1, 2)] {
        clock.advance(Duration::from_secs(step)).unwrap();
        tokens.token().await.unwrap_err();
        assert_eq!(server.count(), sent);
    }
}

#[tokio::test]
async fn a_stalled_or_broken_refusal_keeps_its_retry_after() {
    for stall in [60, 0] {
        let server = Server::start(move |_, _| Reply {
            cut: true,
            stall: Duration::from_secs(stall),
            ..Reply::new(503).body("x").header("retry-after", 17)
        })
        .await;
        let tokens = OAuth2::new(&server.url, "app").client_credentials().build();
        let error = timeout(Duration::from_secs(8), tokens.token())
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.retry_after(), Some(Duration::from_secs(17)));
        assert!(error.is_transient());
        assert!(error.source().unwrap().to_string().contains("503"));
    }
}
