//! Checks token issuance, renewal and rejection.

mod login;
mod store;

use std::{
    future,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

use kelson_http_client::{Auth, Clock, HttpClient, OAuth2, Token, TokenSource};
use kelson_time::testkit::FakeClock;
use tokio::sync::Notify;

use crate::support::{Reply, Server, at_once, secret, token};

fn access(token: &Token) -> &str {
    token.access_token.expose_secret()
}

// The in-memory store suspends its save on the first poll. Drop the sign-in at that point.
async fn cancel_sign_in(tokens: &TokenSource) {
    let early = tokio::select! {
        biased;
        result = tokens.replace(token("bob", "r-bob")) => Some(result),
        () = future::ready(()) => None,
    };
    assert!(early.is_none(), "sign-in finished early: {early:?}");
}

// Issues `t1`, `t2` and so on.
fn counting(count: &Arc<AtomicUsize>) -> TokenSource {
    counting_on(FakeClock::new(), count, None)
}

fn counting_on(
    clock: FakeClock,
    count: &Arc<AtomicUsize>,
    lifetime: Option<Duration>,
) -> TokenSource {
    let (count, issuing) = (Arc::clone(count), clock.clone());
    TokenSource::builder(move |_| {
        let number = count.fetch_add(1, Ordering::SeqCst) + 1;
        let expires_at = lifetime.map(|lifetime| issuing.wall_time() + lifetime);
        async move {
            let mut token = Token::new(secret(&format!("t{number}")));
            token.expires_at = expires_at;
            Ok(token)
        }
    })
    .clock(clock)
    .build()
}

#[tokio::test]
async fn requests_that_come_at_once_share_one_token() {
    let count = Arc::default();
    let tokens = counting(&count);
    let results = at_once(20, || {
        let tokens = tokens.clone();
        async move { tokens.token().await.unwrap() }
    })
    .await;
    assert!(results.iter().all(|token| access(token) == "t1"));
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_renewal_goes_on_when_its_request_is_dropped() {
    let count = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let finish = Arc::new(Notify::new());
    let tokens = TokenSource::builder({
        let count = Arc::clone(&count);
        let started = Arc::clone(&started);
        let finish = Arc::clone(&finish);
        move |_| {
            let number = count.fetch_add(1, Ordering::SeqCst) + 1;
            let finish = Arc::clone(&finish);
            started.notify_one();
            async move {
                finish.notified().await;
                Ok(Token::new(secret(&format!("t{number}"))))
            }
        }
    })
    .build();

    tokio::select! {
        result = tokens.token() => panic!("renewal finished early: {result:?}"),
        () = started.notified() => {}
    }
    finish.notify_one();
    let results = at_once(20, || {
        let tokens = tokens.clone();
        async move { tokens.token().await.unwrap() }
    })
    .await;
    assert!(results.iter().all(|token| access(token) == "t1"));
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn requests_share_a_failure_for_a_second() {
    let clock = FakeClock::new();
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let count = Arc::clone(&count);
        move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async { Err("down".into()) }
        }
    })
    .clock(clock.clone())
    .build();

    let results = at_once(20, || {
        let tokens = tokens.clone();
        async move { tokens.token().await.is_err() }
    })
    .await;
    assert!(results.iter().all(|failed| *failed));
    assert_eq!(count.load(Ordering::SeqCst), 1);

    clock.advance(Duration::from_secs(1)).unwrap();
    tokens.token().await.unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_token_is_renewed_early_and_the_old_one_covers_a_failure() {
    let clock = FakeClock::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let (clock, calls) = (clock.clone(), Arc::clone(&calls));
        move |_| {
            let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
            let expires_at = clock.wall_time() + Duration::from_secs(3600);
            async move {
                if !first {
                    return Err("down".into());
                }
                let mut token = Token::new(secret("t1"));
                token.expires_at = Some(expires_at);
                Ok(token)
            }
        }
    })
    .clock(clock.clone())
    .build();

    tokens.token().await.unwrap();
    clock.advance(Duration::from_secs(3569)).unwrap();
    tokens.token().await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    clock.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(access(&tokens.token().await.unwrap()), "t1");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // A refused token does not cover the failure.
    tokens.token().await.unwrap().reject();
    tokens.token().await.unwrap_err();
}

#[tokio::test]
async fn a_short_token_is_renewed_halfway() {
    let clock = FakeClock::new();
    let count = Arc::default();
    let tokens = counting_on(clock.clone(), &count, Some(Duration::from_secs(20)));
    for (step, expected) in [(0, "t1"), (9, "t1"), (1, "t2")] {
        clock.advance(Duration::from_secs(step)).unwrap();
        assert_eq!(access(&tokens.token().await.unwrap()), expected);
    }
}

// The clock of this machine is an hour ahead.
#[tokio::test]
async fn a_new_token_that_looks_expired_is_issued_once() {
    let clock = FakeClock::at(SystemTime::UNIX_EPOCH + Duration::from_secs(7200));
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let count = Arc::clone(&count);
        move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async {
                let mut token = Token::new(secret("t1"));
                token.expires_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(3600));
                Ok(token)
            }
        }
    })
    .clock(clock)
    .build();

    let results = at_once(20, || {
        let tokens = tokens.clone();
        async move { tokens.token().await.unwrap() }
    })
    .await;
    assert!(results.iter().all(|token| token.expires_at.is_none()));
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_stuck_or_panicking_function_does_not_block_the_next_request() {
    let clock = FakeClock::new();
    let count = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let tokens = TokenSource::builder({
        let count = Arc::clone(&count);
        let started = Arc::clone(&started);
        move |_| {
            let number = count.fetch_add(1, Ordering::SeqCst) + 1;
            let started = Arc::clone(&started);
            async move {
                match number {
                    1 => panic!("bug"),
                    2 => {
                        started.notify_one();
                        future::pending().await
                    },
                    _ => Ok(Token::new(secret("t"))),
                }
            }
        }
    })
    .clock(clock.clone())
    .build();
    let ask = || {
        let tokens = tokens.clone();
        tokio::spawn(async move { tokens.token().await })
    };

    assert!(ask().await.unwrap_err().is_panic());

    let stuck = ask();
    started.notified().await;
    clock.advance(Duration::from_secs(30)).unwrap();
    let error = stuck.await.unwrap().unwrap_err();
    assert!(error.is_transient(), "{error:?}");

    clock.advance(Duration::from_secs(1)).unwrap();
    ask().await.unwrap().unwrap();
}

#[tokio::test]
async fn a_rejected_token_is_replaced_only_while_it_is_the_current_one() {
    let count = Arc::default();
    let tokens = counting(&count);
    let first = tokens.token().await.unwrap();
    first.reject();
    let second = tokens.token().await.unwrap();
    assert_eq!(access(&second), "t2");
    first.reject();
    assert_eq!(access(&tokens.token().await.unwrap()), "t2");
}

// Some functions only extend the previous token.
#[tokio::test]
async fn a_refused_token_that_the_function_returns_again_counts_as_new() {
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let count = Arc::clone(&count);
        move |previous| {
            count.fetch_add(1, Ordering::SeqCst);
            async move { Ok(previous.unwrap_or_else(|| Token::new(secret("same")))) }
        }
    })
    .build();
    tokens.token().await.unwrap().reject();
    for _ in 0..3 {
        assert_eq!(access(&tokens.token().await.unwrap()), "same");
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_wait_beyond_the_clock_range_falls_back_to_one_second() {
    for (asked, wait) in [(120, 120), (u64::MAX, 1)] {
        let clock = FakeClock::new();
        let server = Server::start(move |_, _| Reply::new(429).header("retry-after", asked)).await;
        let tokens = OAuth2::new(&server.url, "app")
            .clock(clock.clone())
            .client_credentials()
            .build();
        for (step, sent) in [(0, 1), (wait - 1, 1), (1, 2)] {
            clock.advance(Duration::from_secs(step)).unwrap();
            tokens.token().await.unwrap_err();
            assert_eq!(server.count(), sent, "retry-after: {asked}");
        }
    }
}

#[tokio::test]
async fn a_token_goes_in_another_header() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let count = Arc::default();
    let tokens = counting(&count);
    let client = HttpClient::new(&api.url, Auth::token_header("x-shop-token", tokens)).unwrap();
    client.get("/").send().await.unwrap();
    let request = &api.received()[0];
    assert_eq!(request.header("x-shop-token"), Some("t1"));
    assert_eq!(request.header("authorization"), None);
}

#[tokio::test]
async fn an_issuer_delay_keeps_the_original_permanent_cause() {
    use std::{error::Error as _, io};

    use kelson_error::CodedError;
    use kelson_http_client::Error;

    let tokens = TokenSource::builder(|_| async {
        Err(Error::retry_token_after(Duration::from_secs(9), io::Error::other("refused")).into())
    })
    .build();
    let error = tokens.token().await.unwrap_err();
    assert!(!error.is_transient());
    assert_eq!(error.retry_after(), Some(Duration::from_secs(9)));
    assert!(
        error
            .source()
            .unwrap()
            .downcast_ref::<io::Error>()
            .is_some()
    );
}
