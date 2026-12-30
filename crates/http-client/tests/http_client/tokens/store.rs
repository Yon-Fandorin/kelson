//! Checks how a source reconciles its token with the store.

mod process;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

use kelson_http_client::{BoxError, Clock, Error, OAuth2, Token, TokenSource, TokenStore};
use kelson_time::testkit::FakeClock;
use serde_json::json;
use tokio::{
    sync::{Mutex, Notify},
    task::JoinHandle,
};

use super::{access, cancel_sign_in};
use crate::support::{MemoryStore, Received, Reply, Server, secret, token};

const HOUR: Duration = Duration::from_secs(3600);

// Issues `a2` for `r1`, `a3` for `r2` and so on, each for an hour.
async fn rotating() -> Server {
    Server::start(|request: &Received, _| {
        let number: usize = request.form()["refresh_token"][1..].parse().unwrap();
        let next = number + 1;
        Reply::json(json!({
            "access_token": format!("a{next}"),
            "refresh_token": format!("r{next}"),
            "expires_in": 3600,
        }))
    })
    .await
}

fn used(server: &Server) -> Vec<String> {
    let received = server.received();
    received
        .iter()
        .map(|r| r.form()["refresh_token"].clone())
        .collect()
}

#[tokio::test]
async fn two_sources_with_a_locking_store_renew_once() {
    for (locking, expected) in [(true, 1), (false, 2)] {
        let server = rotating().await;
        let mut old = token("a1", "r1");
        old.expires_at = Some(SystemTime::UNIX_EPOCH);
        let mut store = MemoryStore::with(&old).saving_takes(Duration::from_millis(30));
        if locking {
            store = store.locking();
        }
        let oauth = OAuth2::new(&server.url, "app");
        let sources = [
            oauth.signed_in(store.clone()).build(),
            oauth.signed_in(store.clone()).build(),
        ];

        let (first, second) = tokio::join!(sources[0].token(), sources[1].token());
        assert_eq!(access(&first.unwrap()), "a2");
        assert_eq!(access(&second.unwrap()), "a2");
        assert_eq!(server.count(), expected, "locking: {locking}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_sign_in_keeps_the_store_locked_until_the_new_token_is_saved() {
    let mut old = token("a1", "r1");
    old.expires_at = Some(SystemTime::UNIX_EPOCH);
    let store = MemoryStore::with(&old)
        .locking()
        .saving_takes(Duration::from_secs(1));
    let source = || {
        TokenSource::builder(|_| async { Ok(token("a2", "r2")) })
            .store(store.clone())
            .build()
    };
    let (first, second) = (source(), source());

    // The first poll reaches the save, which yields before writing.
    let (login, current) =
        tokio::join!(biased; first.replace(token("bob", "r-bob")), second.token());
    login.unwrap();
    assert_eq!(access(&current.unwrap()), "bob");
    assert_eq!(store.access().as_deref(), Some("bob"));
}

#[tokio::test]
async fn a_store_that_needs_its_own_sign_in_preserves_the_refresh_token() {
    struct Vault {
        fail_lock: bool,
        signed_in: Arc<AtomicBool>,
    }

    impl Vault {
        fn check(&self) -> Result<(), BoxError> {
            if !self.signed_in.load(Ordering::SeqCst) {
                return Err(Error::SignInRequired(BoxError::from("vault").into()).into());
            }
            Ok(())
        }
    }

    impl TokenStore for Vault {
        async fn lock(&self) -> Result<impl Send + 'static, BoxError> {
            if self.fail_lock {
                self.check()?;
            }
            Ok(())
        }

        async fn load(&self) -> Result<Option<Token>, BoxError> {
            self.check()?;
            Ok(None)
        }

        async fn save(&self, _: Option<&Token>) -> Result<(), BoxError> {
            self.check()
        }
    }

    for fail_lock in [false, true] {
        let server = rotating().await;
        let clock = FakeClock::new();
        let signed_in = Arc::new(AtomicBool::new(false));
        let tokens = OAuth2::new(&server.url, "app")
            .clock(clock.clone())
            .refresh_token(secret("r1"))
            .store(Vault {
                fail_lock,
                signed_in: Arc::clone(&signed_in),
            })
            .build();

        let renewal = tokens.token().await.unwrap_err();
        signed_in.store(true, Ordering::SeqCst);
        clock.advance(Duration::from_secs(1)).unwrap();
        assert_eq!(access(&tokens.token().await.unwrap()), "a2");
        assert_eq!(used(&server), ["r1"]);

        signed_in.store(false, Ordering::SeqCst);
        let login = tokens.replace(token("bob", "r-bob")).await.unwrap_err();
        for error in [renewal, login] {
            assert!(
                matches!(error, Error::Token(_)),
                "lock: {fail_lock}, {error:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_token_that_was_not_saved_is_kept_and_a_store_that_is_behind_is_ignored() {
    let clock = FakeClock::new();
    let server = rotating().await;
    let mut old = token("a1", "r1");
    old.expires_at = Some(clock.wall_time());
    let store = MemoryStore::with(&old);
    store.fail_saves(1);
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock.clone())
        .signed_in(store.clone())
        .build();

    assert_eq!(access(&tokens.token().await.unwrap()), "a2");
    assert_eq!(store.access().as_deref(), Some("a1"));

    // The store still has `r1`, which was used.
    clock.advance(HOUR).unwrap();
    assert_eq!(access(&tokens.token().await.unwrap()), "a3");
    assert_eq!(store.access().as_deref(), Some("a3"));

    // Another process signed in.
    clock.advance(HOUR).unwrap();
    store.put(Some(&token("new", "r-new")));
    assert_eq!(access(&tokens.token().await.unwrap()), "new");
    assert_eq!(server.count(), 2);
}

#[tokio::test]
async fn a_refused_refresh_token_is_sent_once_and_a_new_sign_in_goes_on() {
    let clock = FakeClock::new();
    let server = Server::start(|_, _| Reply::new(400).body(r#"{"error":"invalid_grant"}"#)).await;
    let mut old = token("a1", "r1");
    old.expires_at = Some(clock.wall_time());
    let store = MemoryStore::with(&old);
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock.clone())
        .signed_in(store.clone())
        .build();

    for _ in 0..3 {
        let error = tokens.token().await.unwrap_err();
        assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
        clock.advance(Duration::from_secs(1)).unwrap();
    }
    assert_eq!(server.count(), 1);

    store.put(Some(&token("a9", "r9")));
    assert_eq!(access(&tokens.token().await.unwrap()), "a9");
}

#[tokio::test]
async fn the_store_wins_over_the_refresh_token_from_the_settings() {
    let server = Server::start(|request: &Received, _| {
        let used = &request.form()["refresh_token"];
        Reply::json(json!({
            "access_token": format!("a-{used}"),
            "refresh_token": format!("{used}+"),
            "expires_in": 3600,
        }))
    })
    .await;
    let clock = FakeClock::new();
    let store = MemoryStore::default();
    let oauth = OAuth2::new(&server.url, "app").clock(clock.clone());
    let start = || {
        oauth
            .refresh_token(secret("r"))
            .store(store.clone())
            .build()
    };

    assert_eq!(access(&start().token().await.unwrap()), "a-r");
    // After a restart the saved token still works, and later its refresh token is used.
    let tokens = start();
    assert_eq!(access(&tokens.token().await.unwrap()), "a-r");
    clock.advance(HOUR).unwrap();
    assert_eq!(access(&tokens.token().await.unwrap()), "a-r+");

    assert_eq!(used(&server), ["r", "r+"]);
}

// Another source got the same access token with another refresh token.
#[tokio::test]
async fn the_refresh_token_of_the_store_counts_even_if_the_access_token_is_the_same() {
    let server = rotating().await;
    let clock = FakeClock::new();
    let store = MemoryStore::with(&token("a1", "r1"));
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock)
        .signed_in(store.clone())
        .build();
    let first = tokens.token().await.unwrap();
    store.put(Some(&token("a1", "r2")));
    first.reject();
    assert_eq!(access(&tokens.token().await.unwrap()), "a3");
    assert_eq!(used(&server), ["r2"]);
}

#[tokio::test]
async fn only_a_change_in_whole_seconds_updates_the_saved_expiry() {
    for (seconds, expected) in [(60, "a2"), (61, "a1")] {
        let clock = FakeClock::new();
        let server = rotating().await;
        let store = MemoryStore::default();
        let tokens = OAuth2::new(&server.url, "app")
            .clock(clock.clone())
            .signed_in(store.clone())
            .build();
        let mut first = token("a1", "r1");
        first.expires_at = Some(clock.wall_time() + Duration::from_millis(60_500));
        tokens.replace(first.clone()).await.unwrap();

        // Saving rounds down to 60 seconds. Only 61 means that another source extended it.
        first.expires_at = Some(clock.wall_time() + Duration::from_secs(seconds));
        store.put(Some(&first));
        clock.advance(Duration::from_secs(31)).unwrap();
        assert_eq!(
            access(&tokens.token().await.unwrap()),
            expected,
            "{seconds}"
        );
    }
}

#[tokio::test]
async fn a_store_that_fails_again_and_again_does_not_bring_back_a_used_refresh_token() {
    let server = rotating().await;
    let clock = FakeClock::new();
    let mut old = token("a1", "r1");
    old.expires_at = Some(clock.wall_time());
    let store = MemoryStore::with(&old);
    store.fail_saves(3);
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock.clone())
        .signed_in(store.clone())
        .build();
    for expected in ["a2", "a3", "a4", "a5"] {
        assert_eq!(access(&tokens.token().await.unwrap()), expected);
        clock.advance(HOUR).unwrap();
    }
    assert_eq!(used(&server), ["r1", "r2", "r3", "r4"]);
    assert_eq!(store.access().as_deref(), Some("a5"));
}

#[tokio::test]
async fn a_refused_token_does_not_come_back_from_a_store_that_failed() {
    let store = MemoryStore::with(&Token::new(secret("t0")));
    store.fail_saves(1);
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder(move |_| {
        let number = count.fetch_add(1, Ordering::SeqCst) + 1;
        async move { Ok(Token::new(secret(&format!("t{number}")))) }
    })
    .store(store)
    .build();
    for expected in ["t0", "t1", "t2"] {
        let token = tokens.token().await.unwrap();
        assert_eq!(access(&token), expected);
        token.reject();
    }
}

#[tokio::test]
async fn a_failed_sign_out_or_sign_in_does_not_bring_back_a_used_refresh_token() {
    for dropped in [false, true] {
        let server = rotating().await;
        let clock = FakeClock::new();
        let mut old = token("a1", "r1");
        old.expires_at = Some(clock.wall_time());
        let store = MemoryStore::with(&old).saving_takes(Duration::from_millis(20));
        store.fail_saves(2);
        let tokens = OAuth2::new(&server.url, "app")
            .clock(clock.clone())
            .signed_in(store.clone())
            .build();
        assert_eq!(access(&tokens.token().await.unwrap()), "a2");
        if dropped {
            cancel_sign_in(&tokens).await;
        } else {
            tokens.clear().await.unwrap_err();
        }
        clock.advance(HOUR).unwrap();
        assert_eq!(access(&tokens.token().await.unwrap()), "a3");
        assert_eq!(used(&server), ["r1", "r2"], "dropped: {dropped}");
    }
}

#[tokio::test]
async fn a_sign_out_elsewhere_after_replace_stops_renewal() {
    let server = rotating().await;
    let clock = FakeClock::new();
    let store = MemoryStore::default();
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock.clone())
        .signed_in(store.clone())
        .build();
    let mut first = token("a1", "r1");
    first.expires_at = Some(clock.wall_time() + HOUR);
    tokens.replace(first).await.unwrap();

    store.put(None);
    clock.advance(HOUR).unwrap();
    let error = tokens.token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
    assert_eq!(server.count(), 0);
}

#[tokio::test]
async fn a_sign_out_elsewhere_after_the_first_renewal_stops_the_next_one() {
    let server = rotating().await;
    let clock = FakeClock::new();
    let store = MemoryStore::default();
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock.clone())
        .refresh_token(secret("r1"))
        .store(store.clone())
        .build();
    assert_eq!(access(&tokens.token().await.unwrap()), "a2");

    store.put(None);
    clock.advance(HOUR).unwrap();
    let error = tokens.token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
    assert_eq!(used(&server), ["r1"]);
}

#[tokio::test]
async fn a_sign_in_that_wrote_despite_an_error_supersedes_a_recent_failure() {
    struct LostReply(MemoryStore);

    impl TokenStore for LostReply {
        async fn load(&self) -> Result<Option<Token>, BoxError> {
            self.0.load().await
        }

        async fn save(&self, token: Option<&Token>) -> Result<(), BoxError> {
            self.0.put(token);
            Err("lost the reply".into())
        }
    }

    let tokens = OAuth2::new("http://127.0.0.1:1/token", "app")
        .clock(FakeClock::new())
        .signed_in(LostReply(MemoryStore::default()))
        .build();
    let error = tokens.token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");

    tokens.replace(token("bob", "r-bob")).await.unwrap_err();
    assert_eq!(access(&tokens.token().await.unwrap()), "bob");
}

#[tokio::test]
async fn a_sign_out_elsewhere_counts_even_if_this_source_could_not_save() {
    let server = rotating().await;
    let clock = FakeClock::new();
    let mut old = token("a1", "r1");
    old.expires_at = Some(clock.wall_time());
    let store = MemoryStore::with(&old).locking();
    store.fail_saves(1);
    let oauth = OAuth2::new(&server.url, "app").clock(clock.clone());
    let source = || oauth.signed_in(store.clone()).build();
    let (first, second) = (source(), source());
    assert_eq!(access(&first.token().await.unwrap()), "a2");
    second.clear().await.unwrap();

    clock.advance(HOUR).unwrap();
    let error = first.token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
    assert_eq!(server.count(), 1);
}

// The store lets a later change wait for a write that was abandoned.
#[tokio::test]
async fn a_store_that_finishes_its_writes_in_order_keeps_a_sign_out() {
    struct Writing {
        saved: MemoryStore,
        clock: FakeClock,
        finish: Arc<Notify>,
        last: Mutex<Option<JoinHandle<()>>>,
    }

    impl Writing {
        async fn finish_write(&self) -> Result<(), BoxError> {
            let mut last = self.last.lock().await;
            if let Some(write) = last.as_mut() {
                self.finish.notify_one();
                write.await?;
                *last = None;
            }
            Ok(())
        }
    }

    impl TokenStore for Writing {
        async fn load(&self) -> Result<Option<Token>, BoxError> {
            self.finish_write().await?;
            self.saved.load().await
        }

        async fn save(&self, token: Option<&Token>) -> Result<(), BoxError> {
            self.finish_write().await?;
            let Some(token) = token.cloned() else {
                self.saved.put(None);
                return Ok(());
            };

            // The write outlives the timeout. The next call lets it finish.
            let mut last = self.last.lock().await;
            let saved = self.saved.clone();
            let finish = Arc::clone(&self.finish);
            let write = last.insert(tokio::spawn(async move {
                finish.notified().await;
                saved.put(Some(&token));
            }));
            self.clock.advance(Duration::from_secs(5))?;
            write.await?;
            *last = None;
            Ok(())
        }
    }

    let clock = FakeClock::new();
    let server = rotating().await;
    let mut old = token("a1", "r1");
    old.expires_at = Some(clock.wall_time());
    let saved = MemoryStore::with(&old);
    let store = Writing {
        saved: saved.clone(),
        clock: clock.clone(),
        finish: Arc::default(),
        last: Mutex::default(),
    };
    let tokens = OAuth2::new(&server.url, "app")
        .clock(clock)
        .signed_in(store)
        .build();
    assert_eq!(access(&tokens.token().await.unwrap()), "a2");
    assert_eq!(saved.access().as_deref(), Some("a1"));

    tokens.clear().await.unwrap();
    assert_eq!(saved.access(), None);
    let error = tokens.token().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
}

#[tokio::test]
async fn a_token_that_expires_while_it_is_saved_is_a_failure() {
    struct Slow(FakeClock);

    impl TokenStore for Slow {
        async fn load(&self) -> Result<Option<Token>, BoxError> {
            Ok(None)
        }

        async fn save(&self, _: Option<&Token>) -> Result<(), BoxError> {
            self.0.advance(Duration::from_secs(2))?;
            Ok(())
        }
    }

    let clock = FakeClock::new();
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let (clock, count) = (clock.clone(), Arc::clone(&count));
        move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            let mut token = Token::new(secret("t"));
            token.expires_at = Some(clock.wall_time() + Duration::from_secs(1));
            async move { Ok(token) }
        }
    })
    .store(Slow(clock.clone()))
    .clock(clock)
    .build();
    for _ in 0..2 {
        let error = tokens.token().await.unwrap_err();
        assert!(
            matches!(error, Error::Token(_)) && error.is_transient(),
            "{error:?}"
        );
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
}
