//! Checks the address and the headers of a request.

use std::{
    error::Error as _,
    future, io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use kelson_http_client::{
    Attempt, Auth, BoxError, Error, HttpClient, HttpClientBuilder, RateLimit, Resend, SendHandler,
    reqwest::{self, Request, Url, dns, redirect::Policy},
};
use kelson_time::testkit::FakeClock;
use tokio::time::{Duration, Instant, timeout};

use crate::support::{Reply, Server, secret};

fn builder(url: impl Into<String>) -> HttpClientBuilder {
    HttpClient::builder(url, Auth::header("x-api-key", secret("key")))
}

#[tokio::test]
async fn a_path_is_appended_to_the_address() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    for base in [format!("{}/v1", api.url), format!("{}/v1/", api.url)] {
        let client = builder(base).build().unwrap();
        let next = format!("{}/v2/orders?page=2", api.url);
        for path in ["/orders", "orders", "/documents:batch", "docs:batch", &next] {
            client
                .get(path)
                .query(&[("a", "b c")])
                .send()
                .await
                .unwrap();
        }
    }
    let paths: Vec<_> = api.received().into_iter().map(|r| r.path).collect();
    let expected = [
        "/v1/orders?a=b+c",
        "/v1/orders?a=b+c",
        "/v1/documents:batch?a=b+c",
        "/v1/docs:batch?a=b+c",
        "/v2/orders?page=2&a=b+c",
    ];
    assert_eq!(paths, [expected, expected].concat());
}

#[tokio::test]
async fn a_path_uses_the_parsed_base_without_surrounding_spaces() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    for prefix in ["/v1", ""] {
        let client = builder(format!(" {}{prefix} ", api.url)).build().unwrap();
        client.get("/orders").send().await.unwrap();
        assert_eq!(
            api.received().last().unwrap().path,
            format!("{prefix}/orders")
        );
    }
}

#[tokio::test]
async fn another_address_is_refused_before_anything_is_sent() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let other = Server::start(|_, _| Reply::new(200)).await;
    let client = builder(&api.url).build().unwrap();
    let error = client
        .get(format!("{}/file?signature=abc", other.url))
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Setup(_)), "{error:?}");
    assert!(error.to_string().contains(&other.url), "{error}");
    assert!(!error.to_string().contains("abc"), "{error}");
    let swapped = |r: reqwest::RequestBuilder| {
        drop(r);
        reqwest::Client::new().get(&other.url)
    };
    client.get("/").with(swapped).send().await.unwrap_err();
    assert_eq!(api.count() + other.count(), 0);
}

#[tokio::test]
async fn before_send_cannot_change_the_origin() {
    struct ChangeOrigin(Url);

    impl SendHandler for ChangeOrigin {
        fn before_send(&mut self, _: usize, request: &mut Request) -> Result<(), BoxError> {
            *request.url_mut() = self.0.clone();
            Ok(())
        }
    }

    let api = Server::start(|_, _| Reply::new(200)).await;
    let other = Server::start(|_, _| Reply::new(200)).await;
    let target = Url::parse(&format!("{}/secret?key=hidden", other.url)).unwrap();
    let mut handler = ChangeOrigin(target.clone());
    let client = builder(&api.url)
        .before_send(move |request| {
            *request.url_mut() = target.clone();
            Ok(())
        })
        .build()
        .unwrap();

    let plain = builder(&api.url).build().unwrap();
    for result in [
        client.get("/").send().await,
        plain.get("/").send_with_handler(&mut handler).await,
    ] {
        let error = result.unwrap_err();
        assert!(matches!(error, Error::Setup(_)), "{error:?}");
        assert!(!format!("{error} {error:?}").contains("hidden"));
    }
    assert_eq!(api.count() + other.count(), 0);
}

#[tokio::test]
async fn before_send_preserves_the_error_and_stops_the_attempt() {
    struct Refuse;

    impl SendHandler for Refuse {
        fn before_send(&mut self, _: usize, _: &mut Request) -> Result<(), BoxError> {
            Err(io::Error::other("signing failed").into())
        }

        fn retry(&mut self, _: &Attempt<'_>) -> Option<Duration> {
            panic!("preparation errors must skip retry")
        }
    }

    let api = Server::start(|_, _| Reply::new(200)).await;
    let client = builder(&api.url)
        .before_send(|_| Err(io::Error::other("signing failed").into()))
        .before_send(|_| panic!("the first error must stop the remaining callbacks"))
        .build()
        .unwrap();

    let plain = builder(&api.url).build().unwrap();
    for result in [
        client.get("/").send().await,
        plain.get("/").send_with_handler(&mut Refuse).await,
    ] {
        let error = result.unwrap_err();
        assert!(!error.is_transient());
        assert!(!format!("{error} {error:?}").contains("signing failed"));
        assert!(error.source().unwrap().is::<io::Error>());
        let Error::BeforeSend(cause) = error else {
            panic!("{error:?}");
        };
        let failure = cause.downcast_ref::<io::Error>().unwrap();
        assert_eq!(failure.to_string(), "signing failed");
    }
    assert_eq!(api.count(), 0);
}

#[tokio::test]
async fn before_send_runs_only_after_the_attempt_counts_against_the_limit() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let clock = FakeClock::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let window = Duration::from_secs(1);
    let client = builder(&api.url)
        .clock(clock.clone())
        .rate_limit(&RateLimit::new(1, window))
        .before_send({
            let calls = Arc::clone(&calls);
            move |_| {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Err("no signature".into());
                }
                Ok(())
            }
        })
        .build()
        .unwrap();

    // Even a failed callback consumes the slot. Poll the next request up to the wait.
    client.get("/").send().await.unwrap_err();
    let second = client.get("/").send();
    tokio::pin!(second);
    tokio::select! {
        biased;
        result = &mut second => panic!("the request did not wait: {result:?}"),
        () = future::ready(()) => {},
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    clock.advance(window).unwrap();
    timeout(Duration::from_secs(10), second)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(api.count(), 1);
}

#[tokio::test]
async fn wrong_settings_are_reported() {
    for base in [
        "api.example.com",
        "ftp://api.example.com",
        "https://user@api.example.com",
        "https://api.example.com?a=b",
        "https://api.example.com#a",
    ] {
        let error = builder(base).build().unwrap_err();
        assert!(matches!(error, Error::Setup(_)), "{base}: {error:?}");
    }

    let url = "http://127.0.0.1";
    for wrong in [
        builder(url)
            .follow_redirects(Policy::limited(3))
            .reqwest(reqwest::Client::new()),
        builder(url).header("bad name", "value"),
        builder(url).header("name", "bad\nvalue"),
        builder(url).secret_header("name", secret("bad\nvalue")),
        HttpClient::builder(url, Auth::header("bad name", secret("key"))),
        HttpClient::builder(url, Auth::bearer(secret("bad\nvalue"))),
        builder(url)
            .configure(|client| client)
            .reqwest(reqwest::Client::new()),
    ] {
        let error = wrong.build().unwrap_err();
        assert!(matches!(error, Error::Setup(_)), "{error:?}");
        assert!(!format!("{error:?}").contains("bad"), "{error:?}");
    }
}

#[tokio::test]
async fn headers_of_the_client_go_with_every_request() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let client = builder(&api.url)
        .header("x-version", "1")
        .secret_header("x-app-key", secret("app"))
        .before_send(|request| {
            assert!(request.headers()["x-api-key"].is_sensitive());
            assert!(request.headers()["x-app-key"].is_sensitive());
            Ok(())
        })
        .build()
        .unwrap();
    client.get("/").send().await.unwrap();
    // A header of the request wins over one of the client, but not over the credential.
    client
        .get("/")
        .header("x-version", "2")
        .header("user-agent", "mine")
        .header("x-api-key", "other")
        .send()
        .await
        .unwrap();

    let received = api.received();
    for request in &received {
        assert_eq!(request.header("x-api-key"), Some("key"));
        assert_eq!(request.header("x-app-key"), Some("app"));
    }
    let agent = concat!("kelson-http-client/", env!("CARGO_PKG_VERSION"));
    assert_eq!(received[0].header("user-agent"), Some(agent));
    assert_eq!(received[0].header("x-version"), Some("1"));
    assert_eq!(received[1].header("user-agent"), Some("mine"));
    assert_eq!(received[1].header("x-version"), Some("2"));

    let named = builder(&api.url).header("user-agent", "my-app").build();
    named.unwrap().get("/").send().await.unwrap();
    assert_eq!(api.received()[2].header("user-agent"), Some("my-app"));
}

#[tokio::test(start_paused = true)]
async fn connecting_times_out_after_ten_seconds_by_default() {
    struct StalledDns(Arc<AtomicUsize>);

    impl dns::Resolve for StalledDns {
        fn resolve(&self, _: dns::Name) -> dns::Resolving {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(future::pending())
        }
    }

    let count = Arc::new(AtomicUsize::new(0));
    let dns = StalledDns(Arc::clone(&count));
    let client = builder("http://api.example.com")
        .configure(move |http| http.no_proxy().dns_resolver(dns))
        .build()
        .unwrap();
    let start = Instant::now();
    let error = client
        .post("/")
        .resend(Resend::Never)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&error, Error::Request(e) if e.is_connect() && e.is_timeout()),
        "{error:?}"
    );
    assert_eq!(start.elapsed(), Duration::from_secs(10));
    for resend in [
        Resend::Never,
        Resend::IfNotProcessed,
        Resend::EvenIfProcessed,
    ] {
        count.store(0, Ordering::SeqCst);
        let error = client
            .post("/")
            .resend(resend)
            .timeout(Duration::from_secs(1))
            .send()
            .await
            .unwrap_err();
        assert!(
            matches!(&error, Error::Request(e) if e.is_timeout() && !e.is_connect()),
            "{error:?}"
        );
        assert_eq!(count.load(Ordering::SeqCst), 1, "{resend:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_first_read_times_out_after_thirty_seconds_by_default() {
    let api = Server::slow().await;
    let client = builder(&api.url).build().unwrap();
    api.expect_timeout(client.get("/"), Duration::from_secs(30))
        .await;
}

#[tokio::test(start_paused = true)]
async fn configure_changes_the_defaults() {
    let api = Server::slow().await;
    let limit = Duration::from_millis(50);
    let client = builder(&api.url)
        .configure(move |client| client.timeout(limit))
        .configure(|client| client.user_agent("last"))
        .build()
        .unwrap();
    api.expect_timeout(client.post("/"), limit).await;
    assert_eq!(api.received()[0].header("user-agent"), Some("last"));

    let client = builder(&api.url)
        .configure(move |client| client.read_timeout(limit))
        .build()
        .unwrap();
    api.expect_timeout(client.get("/"), limit).await;
}

#[tokio::test]
async fn basic_takes_a_user_with_or_without_a_password() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    for auth in [
        Auth::basic("user", Some(secret("pass"))),
        Auth::basic("key", None),
    ] {
        let client = HttpClient::new(&api.url, auth).unwrap();
        client.get("/").send().await.unwrap();
    }
    let received = api.received();
    let sent: Vec<_> = received.iter().map(|r| r.header("authorization")).collect();
    assert_eq!(sent, [Some("Basic dXNlcjpwYXNz"), Some("Basic a2V5Og==")]);
}

#[tokio::test]
async fn secret_headers_preserve_utf8() {
    let api = Server::start(|_, _| Reply::new(200)).await;
    let client = HttpClient::builder(&api.url, Auth::header("x-key", secret("열쇠")))
        .secret_header("x-name", secret("café"))
        .build()
        .unwrap();
    client.get("/").send().await.unwrap();
    let request = &api.received()[0];
    assert_eq!(request.header("x-key"), Some("열쇠"));
    assert_eq!(request.header("x-name"), Some("café"));
}
