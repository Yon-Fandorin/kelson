//! Checks the address of a sign-in, its callback, and what a sign-in does to requests on their way.

use std::{collections::HashMap, error::Error as _, pin::pin, sync::Arc, time::SystemTime};

use kelson_http_client::{Error, HttpClient, OAuth2, Resend, TokenSource, reqwest::Url};
use kelson_time::testkit::FakeClock;
use tokio::sync::Notify;

use crate::support::{MemoryStore, Reply, Server, secret, token};

fn oauth(url: &str) -> OAuth2 {
    OAuth2::new(url, "app")
        .redirect_uri("http://localhost/callback")
        .parameter("scope", "read write")
}

#[tokio::test]
async fn a_sign_in_ends_with_the_token_of_its_code() {
    let server = Server::start(|_, _| Reply::json(r#"{"access_token":"a"}"#)).await;
    let oauth = oauth(&server.url);
    let sign_in = oauth
        .sign_in("https://auth.example.com/authorize?prompt=consent")
        .unwrap();
    let url = Url::parse(&sign_in.url).unwrap();
    let sent: HashMap<_, _> = url.query_pairs().into_owned().collect();
    for (name, value) in [
        ("prompt", "consent"),
        ("response_type", "code"),
        ("client_id", "app"),
        ("redirect_uri", "http://localhost/callback"),
        ("scope", "read write"),
        ("code_challenge_method", "S256"),
    ] {
        assert_eq!(sent[name], value);
    }
    assert_eq!(sent.len(), 8);
    assert!(sent["state"].len() >= 43 && sent["code_challenge"].len() == 43);

    // Some servers give the query with its `?`, and some send an address in it.
    for start in ["", "?"] {
        let iss = "iss=https://auth.example.com";
        let callback = format!("{start}code=c%2F1&state={}&{iss}", sent["state"]);
        let token = oauth.finish_sign_in(&sign_in.secret, &callback).await;
        assert_eq!(token.unwrap().access_token.expose_secret(), "a");
    }
    let form = server.received()[0].form();
    assert_eq!(form["code"], "c/1");
    assert_eq!(form["redirect_uri"], "http://localhost/callback");
    // The address never shows the verifier.
    assert!(!sign_in.url.contains(&form["code_verifier"]));
    assert!(!format!("{sign_in:?}").contains(&form["code_verifier"]));
}

#[tokio::test]
async fn a_callback_of_another_sign_in_or_without_a_code_is_refused() {
    let server = Server::start(|_, _| Reply::json(r#"{"access_token":"a"}"#)).await;
    let oauth = oauth(&server.url);
    let start = || oauth.sign_in("https://auth.example.com/authorize").unwrap();
    let state = |url: &str| {
        let url = Url::parse(url).unwrap();
        let mut pairs = url.query_pairs();
        pairs
            .find(|(name, _)| name == "state")
            .unwrap()
            .1
            .into_owned()
    };
    let (mine, other) = (start(), start());
    assert_ne!(state(&mine.url), state(&other.url));

    let (mine_state, other_state) = (state(&mine.url), state(&other.url));
    for query in [
        format!("code=c&state={other_state}"),
        "code=c".to_owned(),
        "code=c&state=".to_owned(),
        String::new(),
        format!("state={mine_state}"),
        format!("state={mine_state}&code="),
        format!("state={mine_state}&error=access_denied&code=c"),
        format!("state={mine_state}&error=invalid_scope&error_description=hunter2"),
    ] {
        let error = oauth.finish_sign_in(&mine.secret, &query).await;
        let error = error.unwrap_err();
        assert!(matches!(error, Error::SignInRequired(_)), "{query}");
        assert!(!error.to_string().contains("hunter2"));
        if query.contains("hunter2") {
            let cause = error.source().unwrap();
            assert!(cause.to_string().contains("invalid_scope"), "{cause}");
            assert!(!cause.to_string().contains("hunter2"), "{cause}");
            assert_eq!(cause.source().unwrap().to_string(), "hunter2");
        }
    }
    // A secret that was not made by a sign-in fits no callback.
    let broken = oauth.finish_sign_in(&secret("x"), "code=c&state=x").await;
    broken.unwrap_err();
    assert_eq!(server.count(), 0);

    let error = oauth.sign_in("auth.example.com").unwrap_err();
    assert!(matches!(error, Error::Setup(_)), "{error:?}");
}

#[tokio::test]
async fn a_whole_callback_url_is_reported_as_a_mistake_of_the_application() {
    let oauth = oauth("http://127.0.0.1:1/token");
    let sign_in = oauth.sign_in("https://auth.example.com/authorize").unwrap();
    for start in [
        "http://localhost:8080/callback",
        "com.example.app:/callback",
        "/callback",
    ] {
        let callback = format!("{start}?code=hunter2&state=s");
        let error = oauth.finish_sign_in(&sign_in.secret, &callback).await;
        let error = error.unwrap_err();
        assert!(matches!(error, Error::Setup(_)), "{error:?}");
        assert!(error.to_string().contains("after `?`"), "{error}");
        assert!(!error.to_string().contains("hunter2"), "{error}");
    }
}

fn signed_in(clock: &FakeClock, store: MemoryStore) -> TokenSource {
    OAuth2::new("http://127.0.0.1:1/token", "app")
        .clock(clock.clone())
        .signed_in(store)
        .build()
}

// Alice's order must never go out with Bob's token.
#[tokio::test]
async fn a_request_of_the_previous_sign_in_is_not_sent_again() {
    for status in [401, 429] {
        let arrived = Arc::new(Notify::new());
        let api = Server::start({
            let arrived = Arc::clone(&arrived);
            move |_, _| {
                arrived.notify_one();
                Reply::new(status).header("retry-after", 0)
            }
        })
        .await;
        let store = MemoryStore::with(&token("alice", "r-alice"));
        let tokens = signed_in(&FakeClock::new(), store);
        let client = HttpClient::new(&api.url, tokens.clone()).unwrap();
        let request = client.post("/orders").resend(Resend::EvenIfProcessed);
        let mut sending = pin!(request.body("alice's").send());

        // Leave the response unread until the new sign-in is in place.
        tokio::select! {
            biased;
            () = arrived.notified() => {},
            result = &mut sending => panic!("unexpected response: {result:?}"),
        }
        tokens.replace(token("bob", "r-bob")).await.unwrap();

        let response = sending.await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(api.count(), 1);
        let current = tokens.token().await.unwrap();
        assert_eq!(current.access_token.expose_secret(), "bob");
    }
}

#[tokio::test]
async fn a_request_that_waits_for_a_token_fails_when_the_user_signs_out() {
    let server =
        Server::start(|_, _| Reply::json(r#"{"access_token":"a2","refresh_token":"r2"}"#)).await;
    let api = Server::start(|_, _| Reply::new(200)).await;
    let clock = FakeClock::new();
    let mut old = token("a1", "r1");
    old.expires_at = Some(SystemTime::UNIX_EPOCH);
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock)
        .signed_in(MemoryStore::with(&old))
        .build();
    let client = HttpClient::new(&api.url, tokens.clone()).unwrap();
    let request = client.post("/orders").resend(Resend::Never);

    // Both callers must start waiting for the renewal before clear takes the lock.
    let (sent, waiting, cleared) =
        tokio::join!(biased; request.send(), tokens.token(), tokens.clear());
    cleared.unwrap();
    assert_eq!(server.count(), 1);

    for error in [sent.unwrap_err(), waiting.unwrap_err()] {
        assert!(matches!(error, Error::SignInChanged), "{error:?}");
        assert!(!error.is_transient(), "{error:?}");
    }
    assert_eq!(api.count(), 0);
    let error = tokens.token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
}
