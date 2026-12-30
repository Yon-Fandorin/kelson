//! Checks what happens after a 401.

use std::{
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use kelson_http_client::{
    BoxError, Error, HttpClient, Resend, Token, TokenSource,
    reqwest::{Response, redirect},
};
use kelson_time::testkit::FakeClock;
use tokio::sync::Notify;

use crate::support::{Received, Reply, Server, at_once, secret};

fn counting(count: &Arc<AtomicUsize>) -> TokenSource {
    let count = Arc::clone(count);
    TokenSource::builder(move |_| {
        let number = count.fetch_add(1, Ordering::SeqCst) + 1;
        async move { Ok(Token::new(secret(&format!("t{number}")))) }
    })
    .build()
}

fn accepts(token: &'static str) -> impl Fn(&Received, usize) -> Reply {
    move |request, _| {
        let ok = request.header("authorization") == Some(token);
        Reply::new(if ok { 200 } else { 401 })
    }
}

// Stop polling as soon as the server sees the request. The caller decides when to read the 401.
async fn wait_for_request(
    arrived: &Notify,
    sending: impl Future<Output = Result<Response, Error>>,
) {
    let early = tokio::select! {
        biased;
        () = arrived.notified() => None,
        result = sending => Some(result),
    };
    assert!(
        early.is_none(),
        "request finished before it arrived: {early:?}"
    );
}

#[tokio::test]
async fn many_refusals_of_one_token_renew_it_once() {
    let arrived = Arc::new(Notify::new());
    let api = Server::start({
        let arrived = Arc::clone(&arrived);
        move |request, number| {
            arrived.notify_one();
            accepts("Bearer t2")(request, number)
        }
    })
    .await;
    let count = Arc::default();
    let client = HttpClient::new(&api.url, counting(&count)).unwrap();

    // All ten requests carry the same token before any of them handles a refusal.
    let mut requests = Vec::new();
    for _ in 0..10 {
        let mut sending = Box::pin(client.post("/orders").body("{}").send());
        wait_for_request(&arrived, &mut sending).await;
        requests.push(sending);
    }
    let tasks: Vec<_> = requests.into_iter().map(tokio::spawn).collect();
    for task in tasks {
        assert_eq!(task.await.unwrap().unwrap().status(), 200);
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(api.count(), 20);
}

// A token server may issue the same access token twice.
#[tokio::test]
async fn late_refusals_of_an_old_token_leave_a_new_one_with_the_same_text() {
    let arrived = Arc::new(Notify::new());
    let api = Server::start({
        let arrived = Arc::clone(&arrived);
        move |_, number| {
            arrived.notify_one();
            Reply::new(if number <= 2 { 401 } else { 200 })
        }
    })
    .await;
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let count = Arc::clone(&count);
        move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async { Ok(Token::new(secret("same"))) }
        }
    })
    .build();
    let client = HttpClient::new(&api.url, tokens).unwrap();

    let mut late = pin!(client.post("/late").send());
    wait_for_request(&arrived, &mut late).await;
    assert_eq!(client.post("/soon").send().await.unwrap().status(), 200);
    assert_eq!(late.await.unwrap().status(), 200);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(api.count(), 4);
}

#[tokio::test]
async fn a_query_whose_token_cannot_be_renewed_asks_for_one_only_once() {
    let api = Server::start(|_, _| Reply::new(401)).await;
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder({
        let count = Arc::clone(&count);
        move |_| {
            let first = count.fetch_add(1, Ordering::SeqCst) == 0;
            async move {
                if first {
                    Ok(Token::new(secret("t1")))
                } else {
                    Err("down".into())
                }
            }
        }
    })
    .clock(FakeClock::new())
    .build();
    let client = HttpClient::new(&api.url, tokens).unwrap();
    let results = at_once(5, || {
        let request = client.get("/");
        async move { matches!(request.send().await, Err(Error::Token(_))) }
    })
    .await;
    assert_eq!(results, [true; 5]);
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

// Another process got a token, which ended the one that this source just received.
#[tokio::test]
async fn a_token_that_is_refused_at_once_is_renewed() {
    let api = Server::start(accepts("Bearer t2")).await;
    let count = Arc::default();
    let client = HttpClient::new(&api.url, counting(&count)).unwrap();
    for _ in 0..3 {
        assert_eq!(client.get("/").send().await.unwrap().status(), 200);
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

// The API answers 401 for a missing permission.
#[tokio::test]
async fn an_api_that_always_refuses_costs_one_renewal_for_each_request() {
    let api = Server::start(|_, _| Reply::new(401)).await;
    let count = Arc::default();
    let client = HttpClient::new(&api.url, counting(&count)).unwrap();
    for _ in 0..5 {
        assert_eq!(client.get("/").send().await.unwrap().status(), 401);
    }
    assert_eq!(count.load(Ordering::SeqCst), 6);
    assert_eq!(api.count(), 10);
}

#[tokio::test]
async fn a_request_that_is_sent_once_still_gives_up_the_token() {
    let api = Server::start(accepts("Bearer t2")).await;
    let count = Arc::default();
    let client = HttpClient::new(&api.url, counting(&count)).unwrap();
    let send = |resend| client.post("/orders").resend(resend).send();
    assert_eq!(send(Resend::Never).await.unwrap().status(), 401);
    assert_eq!(api.count(), 1);
    assert_eq!(send(Resend::Never).await.unwrap().status(), 200);
    assert_eq!(api.count(), 2);
}

#[tokio::test]
async fn both_other_settings_send_the_request_again() {
    for resend in [Resend::IfNotProcessed, Resend::EvenIfProcessed] {
        let api = Server::start(accepts("Bearer t2")).await;
        let client = HttpClient::new(&api.url, counting(&Arc::default())).unwrap();
        let response = client.post("/orders").resend(resend).send().await.unwrap();
        assert_eq!(response.status(), 200, "{resend:?}");
        assert_eq!(api.count(), 2, "{resend:?}");
    }
}

#[tokio::test]
async fn a_failed_renewal_after_a_refusal_is_the_result() {
    let api = Server::start(|_, _| Reply::new(401)).await;
    let count = Arc::new(AtomicUsize::new(0));
    let tokens = TokenSource::builder(move |_| {
        let first = count.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            if first {
                Ok(Token::new(secret("t1")))
            } else {
                let reason = BoxError::from("the account was closed");
                Err(Error::SignInRequired(reason.into()).into())
            }
        }
    })
    .build();
    let client = HttpClient::new(&api.url, tokens).unwrap();
    let error = client.get("/").send().await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired(_)), "{error:?}");
}

#[tokio::test]
async fn the_refusal_of_another_host_leaves_the_token() {
    let other = Server::start(|_, _| Reply::new(401)).await;
    let target = format!("{}/file", other.url);
    let api = Server::start(move |_, _| Reply::new(302).header("location", &target)).await;
    let count = Arc::default();
    let client = HttpClient::builder(&api.url, counting(&count))
        .follow_redirects(redirect::Policy::limited(3))
        .build()
        .unwrap();
    for _ in 0..2 {
        assert_eq!(client.get("/file").send().await.unwrap().status(), 401);
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(other.count(), 2);
    assert_eq!(other.received()[0].header("authorization"), None);
}

#[tokio::test]
async fn extra_attempts_after_a_second_refusal_keep_the_replacement_token() {
    let api = Server::start(|_, _| Reply::new(401)).await;
    let count = Arc::default();
    let tokens = counting(&count);
    let client = HttpClient::new(&api.url, tokens.clone()).unwrap();
    client
        .post("/")
        .send_with(|attempt| {
            assert_eq!(attempt.wait().is_some(), attempt.number() == 1);
            (attempt.number() < 3).then_some(Duration::ZERO)
        })
        .await
        .unwrap();
    assert_eq!(api.count(), 3);
    assert_eq!(
        tokens.token().await.unwrap().access_token.expose_secret(),
        "t2"
    );
    assert_eq!(count.load(Ordering::SeqCst), 2);
}
