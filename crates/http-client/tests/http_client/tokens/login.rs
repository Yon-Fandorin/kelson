//! Checks changes of sign-in within one source.

use std::time::{Duration, SystemTime};

use kelson_http_client::{Error, HttpClient, OAuth2, TokenStore};
use kelson_time::testkit::FakeClock;
use serde_json::json;

use super::{access, cancel_sign_in};
use crate::support::{MemoryStore, Reply, Server, secret, token};

// Answers each API request with the token that it carried.
async fn echo() -> Server {
    Server::start(|request, _| {
        Reply::new(200).body(request.header("authorization").unwrap_or_default())
    })
    .await
}

async fn sent_by(client: &HttpClient) -> String {
    client
        .get("/me")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_new_sign_in_and_a_sign_out_count_from_the_next_request() {
    let api = echo().await;
    let store = MemoryStore::with(&token("alice", "r-alice"));
    let tokens = OAuth2::new("http://127.0.0.1:1/token", "app")
        .signed_in(store.clone())
        .build();
    let client = HttpClient::new(&api.url, tokens.clone()).unwrap();
    assert_eq!(sent_by(&client).await, "Bearer alice");

    tokens.replace(token("bob", "r-bob")).await.unwrap();
    assert_eq!(sent_by(&client).await, "Bearer bob");
    assert_eq!(store.access().as_deref(), Some("bob"));

    tokens.clear().await.unwrap();
    let error = client.get("/me").send().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
    assert_eq!(store.access(), None);
    assert_eq!(api.count(), 2);

    tokens.replace(token("carol", "r-carol")).await.unwrap();
    assert_eq!(sent_by(&client).await, "Bearer carol");
}

// The renewal of the old token ends before the new one is saved.
#[tokio::test]
async fn a_sign_in_during_a_renewal_wins() {
    let renewed = json!({"access_token": "alice2", "refresh_token": "r-alice2"});
    // A refusal for Alice must not prompt Bob to sign in again.
    let refused = Reply::new(400).body(r#"{"error":"invalid_grant"}"#);
    for reply in [Reply::json(renewed), refused] {
        let server = Server::start(move |_, _| reply.clone()).await;
        let mut old = token("alice", "r-alice");
        old.expires_at = Some(SystemTime::UNIX_EPOCH);
        let store = MemoryStore::with(&old);
        let tokens = OAuth2::new(&server.url, "app")
            .signed_in(store.clone())
            .build();

        // Poll the renewal first so it holds the source lock when the sign-in starts.
        let (renewal, login) =
            tokio::join!(biased; tokens.token(), tokens.replace(token("bob", "r-bob")));
        login.unwrap();
        assert_eq!(server.count(), 1);

        let error = renewal.unwrap_err();
        assert!(matches!(error, Error::SignInChanged), "{error:?}");
        assert_eq!(access(&tokens.token().await.unwrap()), "bob");
        assert_eq!(store.access().as_deref(), Some("bob"));
    }
}

#[tokio::test]
async fn a_sign_in_that_is_dropped_leaves_what_the_store_has() {
    let store = MemoryStore::with(&token("alice", "r-alice")).saving_takes(Duration::from_secs(1));
    let tokens = OAuth2::new("http://127.0.0.1:1/token", "app")
        .signed_in(store.clone())
        .build();
    assert_eq!(access(&tokens.token().await.unwrap()), "alice");

    cancel_sign_in(&tokens).await;
    // Another process, or the part of the store that went on, saved it after all.
    store.put(Some(&token("bob", "r-bob")));
    assert_eq!(access(&tokens.token().await.unwrap()), "bob");
}

#[tokio::test]
async fn a_failed_sign_in_reports_the_error_and_reads_the_store_again() {
    let store = MemoryStore::with(&token("alice", "r-alice"));
    let tokens = OAuth2::new("http://127.0.0.1:1/token", "app")
        .signed_in(store.clone())
        .build();
    store.fail_saves(1);
    let error = tokens.replace(token("bob", "r-bob")).await.unwrap_err();
    assert!(matches!(error, Error::Token(_)), "{error:?}");
    assert_eq!(access(&tokens.token().await.unwrap()), "alice");
}

#[tokio::test]
async fn a_sign_in_that_times_out_on_the_store_lock_forces_a_reload() {
    let clock = FakeClock::new();
    let store = MemoryStore::with(&token("alice", "r-alice")).locking();
    let tokens = OAuth2::new("http://127.0.0.1:1/token", "app")
        .clock(clock.clone())
        .signed_in(store.clone())
        .build();
    assert_eq!(access(&tokens.token().await.unwrap()), "alice");

    // Another source signs out while this one waits for the store lock.
    let guard = store.lock().await.unwrap();
    let (result, ()) = tokio::join!(
        biased;
        tokens.replace(token("bob", "r-bob")),
        async {
            store.put(None);
            clock.advance(Duration::from_secs(30)).unwrap();
        }
    );
    drop(guard);
    let error = result.unwrap_err();
    assert!(
        matches!(error, Error::Token(_)) && error.is_transient(),
        "{error:?}"
    );

    let error = tokens.token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
}

// The fields are public, so an application may edit the token that it has.
#[tokio::test]
async fn a_token_given_to_replace_is_new_even_if_it_is_a_clone_of_a_refused_one() {
    let store = MemoryStore::with(&token("old", "r"));
    let tokens = OAuth2::new("http://127.0.0.1:1/token", "app")
        .signed_in(store)
        .build();
    let first = tokens.token().await.unwrap();
    first.reject();
    let mut edited = first.clone();
    edited.access_token = secret("new");
    tokens.replace(edited).await.unwrap();
    assert_eq!(access(&tokens.token().await.unwrap()), "new");

    // A late refusal of the old one does not count for the new one.
    first.reject();
    assert_eq!(access(&tokens.token().await.unwrap()), "new");
}
