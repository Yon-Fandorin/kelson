//! Checks limits on how often requests start, with a clock that only the test moves.

use std::{
    future,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use kelson_http_client::{Auth, Clock, Error, HttpClient, RateLimit, Resend, Token, TokenSource};
use kelson_time::testkit::FakeClock;
use tokio::{
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};

use crate::support::{Reply, Server, secret};

fn client(url: &str, clock: &FakeClock, limits: &[&RateLimit]) -> HttpClient {
    let builder = HttpClient::builder(url, Auth::none()).clock(clock.clone());
    let builder = limits.iter().fold(builder, |b, limit| b.rate_limit(limit));
    builder.build().unwrap()
}

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

// Waits until the server got `count` requests, and a little longer to see that no more come.
async fn arrived(server: &Server, count: usize) {
    let waiting = async {
        while server.count() < count {
            sleep(Duration::from_millis(1)).await;
        }
    };
    let result = timeout(seconds(10), waiting).await;
    assert!(result.is_ok(), "{} of {count}", server.count());
    sleep(Duration::from_millis(30)).await;
    assert_eq!(server.count(), count);
}

fn send(
    client: &HttpClient,
    path: &str,
    count: usize,
    limits: &[&RateLimit],
) -> Vec<JoinHandle<u16>> {
    let request = || {
        let request = client.post(path);
        let request = limits.iter().fold(request, |r, limit| r.rate_limit(limit));
        async move { request.send().await.unwrap().status().as_u16() }
    };
    (0..count).map(|_| tokio::spawn(request())).collect()
}

// A fixed window would let four requests start within the second around its end.
#[tokio::test]
async fn a_limit_holds_for_every_span_of_its_length() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let clock = FakeClock::new();
    let limit = RateLimit::new(2, seconds(1));
    let client = client(&api.url, &clock, &[&limit]);

    let _one = send(&client, "/", 1, &[]);
    arrived(&api, 1).await;
    clock.advance(Duration::from_millis(900)).unwrap();
    let _rest = send(&client, "/", 4, &[]);
    arrived(&api, 2).await;
    // The first start is a second ago, the second one 100 ms.
    clock.advance(Duration::from_millis(100)).unwrap();
    arrived(&api, 3).await;
    clock.advance(Duration::from_millis(899)).unwrap();
    arrived(&api, 3).await;
    clock.advance(Duration::from_millis(1)).unwrap();
    arrived(&api, 4).await;
    clock.advance(seconds(1)).unwrap();
    arrived(&api, 5).await;
}

// All requests share the spacing. Only slow ones also count against two longer windows.
#[tokio::test]
async fn a_request_keeps_all_of_its_limits_and_does_not_hold_up_others() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let clock = FakeClock::new();
    let spacing = RateLimit::new(1, Duration::from_millis(200));
    let (second, minute) = (
        RateLimit::new(3, seconds(1)),
        RateLimit::new(5, seconds(60)),
    );
    let client = client(&api.url, &clock, &[&spacing]);

    // The order of the limits and a limit that is given twice make no difference.
    let _slow = send(&client, "/slow", 3, &[&second, &minute]);
    let _more = send(&client, "/slow", 4, &[&minute, &spacing, &second, &minute]);
    let slow_ones = |server: &Server| {
        let received = server.received();
        received.iter().filter(|r| r.path == "/slow").count()
    };
    arrived(&api, 1).await;
    for count in [2, 3] {
        clock.advance(Duration::from_millis(200)).unwrap();
        arrived(&api, count).await;
    }
    // After three starts in 400 ms, the next slow request must wait until 1000 ms.
    clock.advance(Duration::from_millis(200)).unwrap();
    arrived(&api, 3).await;
    let _fast = send(&client, "/fast", 1, &[]);
    arrived(&api, 4).await;
    clock.advance(Duration::from_millis(400)).unwrap();
    arrived(&api, 5).await;
    clock.advance(Duration::from_millis(200)).unwrap();
    arrived(&api, 6).await;
    assert_eq!(slow_ones(&api), 5);

    // Two are left for the next minute, while other kinds go on.
    clock.advance(seconds(50)).unwrap();
    let _fast = send(&client, "/fast", 1, &[]);
    arrived(&api, 7).await;
    assert_eq!(slow_ones(&api), 5);
    clock.advance(seconds(10)).unwrap();
    arrived(&api, 8).await;
    assert_eq!(slow_ones(&api), 6);
}

#[tokio::test]
async fn clients_that_share_a_limit_count_together() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let clock = FakeClock::new();
    let limit = RateLimit::new(1, seconds(1));
    let alice = client(&api.url, &clock, &[&limit]);
    let bob = client(&api.url, &clock, &[&limit.clone()]);
    let _alice = send(&alice, "/", 1, &[]);
    arrived(&api, 1).await;
    let _bob = send(&bob, "/", 1, &[]);
    arrived(&api, 1).await;
    clock.advance(seconds(1)).unwrap();
    arrived(&api, 2).await;
}

#[tokio::test]
async fn a_request_that_is_dropped_while_it_waits_does_not_count() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let clock = FakeClock::new();
    let limit = RateLimit::new(1, seconds(1));
    let client = client(&api.url, &clock, &[&limit]);
    let _first = send(&client, "/", 1, &[]);
    arrived(&api, 1).await;

    // Poll each request once, then drop it before a slot opens.
    for _ in 0..3 {
        tokio::select! {
            biased;
            result = client.post("/").send() => panic!("unexpected response: {result:?}"),
            () = future::ready(()) => {},
        }
    }

    clock.advance(seconds(1)).unwrap();
    let _next = send(&client, "/", 1, &[]);
    arrived(&api, 2).await;
}

#[tokio::test]
async fn a_request_that_is_sent_again_counts_again() {
    let api = Server::start(|_, number| {
        Reply::new(if number == 1 { 503 } else { 200 }).header("retry-after", 0)
    })
    .await;
    let clock = FakeClock::new();
    let limit = RateLimit::new(1, seconds(1));
    let client = client(&api.url, &clock, &[&limit]);
    let request = client.post("/").resend(Resend::EvenIfProcessed);
    let sending = tokio::spawn(request.send());
    arrived(&api, 1).await;
    clock.advance(seconds(1)).unwrap();
    arrived(&api, 2).await;
    assert_eq!(sending.await.unwrap().unwrap().status(), 200);
}

// Issuing a token takes a slot too. Another call may need a renewal by the time its slot opens.
#[tokio::test]
async fn a_token_is_issued_under_the_same_limit_after_the_wait() {
    let api = Server::start(|request, _| match &*request.path {
        "/token" => Reply::json(r#"{"access_token":"t"}"#),
        _ => Reply::new(200),
    })
    .await;
    let clock = FakeClock::new();
    let limit = RateLimit::new(1, seconds(10));
    let issued = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let issuing = client(&api.url, &clock, &[&limit]);
        let (clock, issued) = (clock.clone(), Arc::clone(&issued));
        move |_| {
            let request = issuing.post("/token");
            let expires_at = clock.wall_time() + seconds(25);
            let number = issued.fetch_add(1, Ordering::SeqCst) + 1;
            async move {
                request.send().await?.error_for_status()?;
                let mut token = Token::new(secret(&format!("t{number}")));
                token.expires_at = Some(expires_at);
                Ok(token)
            }
        }
    })
    .clock(clock.clone())
    .build();
    let client = HttpClient::builder(&api.url, tokens)
        .rate_limit(&limit)
        .build()
        .unwrap();

    let _first = send(&client, "/call", 1, &[]);
    arrived(&api, 1).await;
    // The first token lasts 25 s. At 20 s it is past its halfway point, so renewal goes first.
    clock.advance(seconds(10)).unwrap();
    arrived(&api, 2).await;
    let _second = send(&client, "/call", 1, &[]);
    for count in [3, 4] {
        clock.advance(seconds(10)).unwrap();
        arrived(&api, count).await;
    }
    let received = api.received();
    let paths: Vec<_> = received.iter().map(|r| &*r.path).collect();
    assert_eq!(paths, ["/token", "/call", "/token", "/call"]);
    assert_eq!(received[1].header("authorization"), Some("Bearer t1"));
    assert_eq!(received[3].header("authorization"), Some("Bearer t2"));
}

// All of the requests see room in every limit, and then wait for the same token.
#[tokio::test]
async fn a_limit_that_fills_up_while_a_token_is_issued_still_holds() {
    for strict in 0..4 {
        let api = Server::start(|_, _| Reply::new(200)).await;
        let clock = FakeClock::new();
        let tokens = TokenSource::builder(|_| async {
            sleep(Duration::from_millis(20)).await;
            Ok(Token::new(secret("t")))
        });
        // Any of the limits may be the one that is full.
        let limit = |index| RateLimit::new(if index == strict { 1 } else { 10 }, seconds(1));
        let limits: Vec<_> = (0..4).map(limit).collect();
        let client = HttpClient::builder(&api.url, tokens.clock(clock.clone()).build());
        let client = client.build().unwrap();
        let _calls = send(&client, "/", 3, &limits.iter().collect::<Vec<_>>());
        for count in 1..=3 {
            arrived(&api, count).await;
            clock.advance(seconds(1)).unwrap();
        }
    }
}

// Requests that hold the same limits in another order never wait for each other forever.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_requests_with_many_limits_all_end() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let limits: Vec<_> = (0..4)
        .map(|_| RateLimit::new(10, Duration::from_millis(20)))
        .collect();
    let client = HttpClient::builder(&api.url, Auth::none())
        .rate_limit(&limits[3])
        .build()
        .unwrap();
    let forward: Vec<_> = limits.iter().collect();
    let backward: Vec<_> = limits.iter().rev().collect();
    let mut calls = send(&client, "/", 100, &forward);
    calls.extend(send(&client, "/", 100, &backward));
    let all = async {
        for call in calls {
            assert_eq!(call.await.unwrap(), 200);
        }
    };
    timeout(seconds(20), all).await.unwrap();
    assert_eq!(api.count(), 200);
}

// Issuing a new token immediately invalidates the previous one.
async fn orders(clock: &FakeClock, spacing: Duration) -> (Server, HttpClient) {
    let issued = Arc::new(AtomicUsize::new(0));
    let api = Server::start({
        let issued = Arc::clone(&issued);
        move |request, _| {
            let expected = format!("Bearer t{}", issued.load(Ordering::SeqCst));
            let valid = request.header("authorization") == Some(expected.as_str());
            Reply::new(if valid { 200 } else { 401 })
        }
    })
    .await;
    let tokens = TokenSource::builder({
        let clock = clock.clone();
        move |_| {
            let number = issued.fetch_add(1, Ordering::SeqCst) + 1;
            let mut token = Token::new(secret(&format!("t{number}")));
            token.expires_at = Some(clock.wall_time() + seconds(60));
            future::ready(Ok(token))
        }
    })
    .clock(clock.clone())
    .build();
    let client = HttpClient::builder(&api.url, tokens)
        .rate_limit(&RateLimit::new(1, spacing))
        .resend(Resend::Never)
        .build()
        .unwrap();
    (api, client)
}

#[tokio::test]
async fn a_long_queue_can_outlast_three_tokens() {
    let clock = FakeClock::new();
    let (api, client) = orders(&clock, seconds(1)).await;
    let mut queue = JoinSet::new();
    for _ in 0..200 {
        queue.spawn(client.post("/orders").send());
    }
    while let Some(result) = timeout(seconds(5), queue.join_next()).await.unwrap() {
        assert_eq!(result.unwrap().unwrap().status(), 200);
        clock.advance(seconds(1)).unwrap();
    }
    assert_eq!(api.count(), 200);
}

#[tokio::test]
async fn queued_orders_use_a_token_renewed_by_a_later_request() {
    let clock = FakeClock::new();
    let (api, client) = orders(&clock, seconds(10)).await;
    let mut queue = JoinSet::new();
    for _ in 0..5 {
        queue.spawn(client.post("/orders").send());
    }
    for _ in 0..3 {
        let result = queue.join_next().await.unwrap().unwrap();
        assert_eq!(result.unwrap().status(), 200);
        clock.advance(seconds(10)).unwrap();
    }

    // Start renewal at 30 seconds before polling the waiting orders again.
    let mut later = Box::pin(client.post("/later").send());
    tokio::select! {
        biased;
        result = &mut later => panic!("unexpected response: {result:?}"),
        () = future::ready(()) => {},
    }
    queue.spawn(later);
    while let Some(result) = timeout(seconds(5), queue.join_next()).await.unwrap() {
        assert_eq!(result.unwrap().unwrap().status(), 200);
        clock.advance(seconds(10)).unwrap();
    }
    assert_eq!(api.count(), 6);
    assert_eq!(api.received()[3].header("authorization"), Some("Bearer t2"));
}

#[tokio::test]
async fn a_wait_with_a_live_token_breaks_a_run_of_expirations() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let clock = FakeClock::new();
    let limit = RateLimit::new(1, seconds(10));
    let issuer = client(&api.url, &clock, &[&limit]);
    let tokens = TokenSource::builder({
        let issuer = issuer.clone();
        let clock = clock.clone();
        let issued = AtomicUsize::new(0);
        move |_| {
            let request = issuer.post("/token");
            let lifetime = [10, 15, 10, 15][issued.fetch_add(1, Ordering::SeqCst)];
            let expires_at = clock.wall_time() + seconds(lifetime);
            async move {
                request.send().await?;
                let mut token = Token::new(secret("short"));
                token.expires_at = Some(expires_at);
                Ok(token)
            }
        }
    })
    .clock(clock.clone())
    .build();
    let client = HttpClient::builder(&api.url, tokens)
        .rate_limit(&limit)
        .build()
        .unwrap();
    let mut order = tokio::spawn(client.post("/orders").send());
    for count in 1..=5 {
        tokio::select! {
            () = arrived(&api, count) => {},
            result = &mut order => panic!("order finished early: {result:?}"),
        }
        clock.advance(seconds(10)).unwrap();
        if count == 2 {
            // At 20 seconds the second token is still valid, but another request goes first.
            issuer.get("/other").send().await.unwrap();
        }
    }
    let result = timeout(seconds(2), order).await.unwrap().unwrap();
    assert_eq!(result.unwrap().status(), 200);
    assert_eq!(api.received()[5].path, "/orders");
}

#[tokio::test]
async fn a_shared_limit_allows_a_live_token_past_renewal_but_never_an_expired_one() {
    for lifetime in [15, 10] {
        let api = Server::start(|_, _| Reply::new(200)).await;
        let clock = FakeClock::new();
        let limit = RateLimit::new(1, seconds(10));
        let tokens = TokenSource::builder({
            let issuer = client(&api.url, &clock, &[&limit]);
            let clock = clock.clone();
            move |_| {
                let request = issuer.post("/token");
                let expires_at = clock.wall_time() + seconds(lifetime);
                async move {
                    request.send().await?;
                    let mut token = Token::new(secret("short"));
                    token.expires_at = Some(expires_at);
                    Ok(token)
                }
            }
        })
        .clock(clock.clone())
        .build();
        let api_client = HttpClient::builder(&api.url, tokens)
            .rate_limit(&limit)
            .build()
            .unwrap();
        let call = tokio::spawn(api_client.get("/call").send());
        let issues = if lifetime == 15 { 1 } else { 3 };
        for count in 1..=issues {
            arrived(&api, count).await;
            clock.advance(seconds(10)).unwrap();
        }
        let result = timeout(seconds(1), call).await.unwrap().unwrap();
        let received = api.received();
        if lifetime == 15 {
            assert_eq!(result.unwrap().status(), 200);
            assert_eq!(received.len(), 2);
            assert_eq!(received[1].path, "/call");
            assert_eq!(received[1].header("authorization"), Some("Bearer short"));
        } else {
            let error = result.unwrap_err();
            assert!(matches!(error, Error::Token(_)));
            assert!(error.is_transient());
            assert!(received.iter().all(|request| request.path == "/token"));
        }
    }
}

#[tokio::test]
async fn a_token_held_through_a_wait_still_respects_refusal_and_sign_out() {
    for sign_out in [false, true] {
        let api = Server::start(|_, _| Reply::new(200)).await;
        let clock = FakeClock::new();
        let limit = RateLimit::new(1, seconds(10));
        let issuer = client(&api.url, &clock, &[&limit]);
        let tokens = TokenSource::builder(move |previous| {
            let issuer = issuer.clone();
            async move {
                if previous.is_some() {
                    return Ok(Token::new(secret("new")));
                }
                issuer.post("/token").send().await?;
                Ok(Token::new(secret("old")))
            }
        })
        .clock(clock.clone())
        .build();
        let client = HttpClient::builder(&api.url, tokens.clone())
            .rate_limit(&limit)
            .build()
            .unwrap();
        let call = tokio::spawn(client.get("/call").send());
        arrived(&api, 1).await;
        if sign_out {
            tokens.clear().await.unwrap();
        } else {
            tokens.token().await.unwrap().reject();
        }
        clock.advance(seconds(10)).unwrap();
        let result = timeout(seconds(2), call).await.unwrap().unwrap();
        if sign_out {
            assert!(matches!(result, Err(Error::SignInChanged)));
            assert_eq!(api.count(), 1);
        } else {
            assert_eq!(result.unwrap().status(), 200);
            assert_eq!(
                api.received()[1].header("authorization"),
                Some("Bearer new")
            );
        }
    }
}
