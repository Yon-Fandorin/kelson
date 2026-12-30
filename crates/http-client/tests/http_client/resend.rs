//! Checks when a request is sent again and how long the client waits.

use std::{
    io,
    net::TcpListener,
    pin::Pin,
    sync::atomic::{AtomicUsize, Ordering},
    task::{Context, Poll},
    time::{Duration, Instant, SystemTime},
};

use http_body::{Body, Frame};
use kelson_http_client::{
    Attempt, Auth, BoxError, Clock, Error, HttpClient, Resend, SendHandler, Token, TokenSource,
    reqwest::{
        Body as RequestBody, Method, Request, Response,
        header::{HeaderMap, HeaderValue},
        redirect::Policy,
    },
    retry_after,
};
use kelson_time::testkit::FakeClock;
use tokio::{net::TcpSocket, sync::Notify, time::timeout};

use crate::support::{Reply, Server, secret};

fn client(url: &str) -> HttpClient {
    HttpClient::new(url, Auth::bearer(secret("key"))).unwrap()
}

// Asks for no wait, so that the tests do not wait either.
fn at_once(status: u16) -> Reply {
    Reply::new(status).header("retry-after", 0)
}

// Advance through retry delays immediately. Token renewal deadlines use sleep_until and stay put.
#[derive(Clone, Default)]
struct RetryClock(FakeClock);

impl Clock for RetryClock {
    fn now(&self) -> Instant {
        self.0.now()
    }

    fn wall_time(&self) -> SystemTime {
        self.0.wall_time()
    }

    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.0.sleep_until(deadline)
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move { self.0.advance(duration).unwrap() })
    }
}

#[tokio::test]
async fn each_setting_covers_its_statuses() {
    use Resend::{EvenIfProcessed, IfNotProcessed, Never};

    struct Defaults;
    impl SendHandler for Defaults {}

    for (status, resend, sent) in [
        (429, Never, 1),
        (429, IfNotProcessed, 1),
        (429, EvenIfProcessed, 3),
        (502, Never, 1),
        (502, IfNotProcessed, 1),
        (502, EvenIfProcessed, 3),
        (503, Never, 1),
        (503, IfNotProcessed, 1),
        (503, EvenIfProcessed, 3),
        (504, Never, 1),
        (504, IfNotProcessed, 1),
        (504, EvenIfProcessed, 3),
        (500, EvenIfProcessed, 1),
        (404, EvenIfProcessed, 1),
        // A fixed key cannot be renewed.
        (401, EvenIfProcessed, 1),
    ] {
        let api = Server::start(move |_, _| at_once(status)).await;
        let client = client(&api.url);
        let request = || client.post("/").resend(resend);
        assert_eq!(request().send().await.unwrap().status(), status);
        assert_eq!(api.count(), sent, "{status} {resend:?}");
        let response = request().send_with_handler(&mut Defaults).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(api.count(), 2 * sent, "{status} {resend:?}");
    }
}

#[tokio::test]
async fn a_request_can_disable_the_retries_of_its_client() {
    let api = Server::start(|_, _| at_once(503)).await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .resend(Resend::EvenIfProcessed)
        .build()
        .unwrap();
    let order = client.post("/orders").resend(Resend::Never);
    assert_eq!(order.send().await.unwrap().status(), 503);
    assert_eq!(api.count(), 1);
}

#[tokio::test]
async fn a_fragment_does_not_prevent_retries() {
    let api = Server::start(|_, number| match number {
        1 => at_once(503),
        2 => at_once(401),
        _ => Reply::new(200),
    })
    .await;
    let tokens = TokenSource::builder(|_| async { Ok(Token::new(secret("t"))) }).build();
    let client = HttpClient::new(&api.url, tokens).unwrap();
    let response = client.get("/orders#top").send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(api.count(), 3);
}

#[tokio::test]
async fn only_safe_methods_are_sent_again_when_they_may_have_been_processed() {
    for (method, sent) in [
        (Method::GET, 3),
        (Method::HEAD, 3),
        (Method::OPTIONS, 3),
        (Method::TRACE, 3),
        (Method::QUERY, 3),
        (Method::PUT, 1),
        (Method::DELETE, 1),
        (Method::POST, 1),
        (Method::PATCH, 1),
    ] {
        let api = Server::start(|_, _| at_once(503)).await;
        let request = client(&api.url).request(method.clone(), "/");
        request.send().await.unwrap();
        assert_eq!(api.count(), sent, "{method}");
    }
}

// reqwest normally retries a refused HTTP/2 stream below the client's retry loop.
#[cfg(feature = "http2")]
#[tokio::test]
async fn a_refused_stream_is_not_retried_by_reqwest() {
    use std::{error::Error as _, iter};

    use h2::{Reason, server};
    use tokio::net::TcpListener as AsyncListener;

    let listener = AsyncListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let client = HttpClient::builder(url, Auth::none())
        .configure(|http| http.no_proxy().http2_prior_knowledge())
        .build()
        .unwrap();
    let request = client.post("/orders").resend(Resend::Never);
    let mut streams = 0;
    let refuse = async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut connection = server::handshake(socket).await.unwrap();
        while let Some(stream) = connection.accept().await {
            let (_, mut response) = stream.unwrap();
            streams += 1;
            response.send_reset(Reason::REFUSED_STREAM);
        }
    };

    let error = tokio::select! {
        result = request.send() => result.unwrap_err(),
        () = refuse => panic!("the HTTP/2 connection closed before the reset reached the client"),
    };
    assert_eq!(streams, 1);
    let mut causes = iter::successors(error.source(), |&cause| cause.source());
    let reset = causes.find_map(|cause| cause.downcast_ref::<h2::Error>());
    assert_eq!(
        reset.and_then(h2::Error::reason),
        Some(Reason::REFUSED_STREAM),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_request_is_sent_at_most_four_times() {
    let api = Server::start(|_, number| {
        at_once(match number {
            1 => 503,
            2 => 401,
            3 => 429,
            4 => 401,
            _ => 200,
        })
    })
    .await;
    let tokens = TokenSource::builder(|_| async { Ok(Token::new(secret("t"))) }).build();
    let client = HttpClient::new(&api.url, tokens).unwrap();
    assert_eq!(client.get("/").send().await.unwrap().status(), 401);
    assert_eq!(api.count(), 4);
}

#[tokio::test]
async fn before_send_signs_each_attempt_once_with_the_current_token() {
    #[derive(Debug, PartialEq)]
    enum Event {
        Sending(usize),
        Received(usize, u16),
        Retry(usize),
    }
    use Event::{Received, Retry, Sending};

    struct Record<'a>(&'a mut Vec<Event>);

    impl SendHandler for Record<'_> {
        fn before_send(&mut self, number: usize, request: &mut Request) -> Result<(), BoxError> {
            assert!(request.headers().contains_key("x-signature"));
            request.headers_mut().append("x-attempt", number.into());
            self.0.push(Sending(number));
            Ok(())
        }

        fn on_response(&mut self, number: usize, response: &Response) {
            self.0.push(Received(number, response.status().as_u16()));
        }

        fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
            self.0.push(Retry(attempt.number()));
            attempt.wait()
        }
    }

    let api = Server::start(|_, number| match number {
        1 => at_once(401),
        2 => at_once(503),
        _ => Reply::new(200),
    })
    .await;
    let tokens = TokenSource::builder(|previous| async move {
        Ok(Token::new(secret(if previous.is_some() {
            "new"
        } else {
            "old"
        })))
    })
    .build();
    let attempt = AtomicUsize::new(0);
    let client = HttpClient::builder(&api.url, tokens)
        .header("x-version", "v1")
        .before_send(move |request| {
            let number = attempt.fetch_add(1, Ordering::SeqCst) + 1;
            request.url_mut().set_path("/signed");
            request
                .url_mut()
                .query_pairs_mut()
                .append_pair("attempt", &number.to_string());
            Ok(())
        })
        .before_send(|request| {
            let version = request.headers()["x-version"].to_str()?;
            let token = request.headers()["authorization"].to_str()?;
            let query = request.url().query().unwrap();
            let body = request.body().and_then(RequestBody::as_bytes).unwrap();
            let value = format!("{version}/{token}/{query}/{}", body.len());
            request.headers_mut().append("x-signature", value.parse()?);
            Ok(())
        })
        .build()
        .unwrap();

    let mut events = Vec::new();
    let handler: &mut dyn SendHandler = &mut Record(&mut events);
    let request = client.get("/query").body("abc");
    let response = request.send_with_handler(handler).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        events,
        [
            Sending(1),
            Received(1, 401),
            Retry(1),
            Sending(2),
            Received(2, 503),
            Retry(2),
            Sending(3),
            Received(3, 200),
        ]
    );
    let requests = api.received();
    assert_eq!(requests.len(), 3);
    for (request, (number, token)) in requests.iter().zip([(1, "old"), (2, "new"), (3, "new")]) {
        assert_eq!(request.path, format!("/signed?attempt={number}"));
        assert_eq!(request.header("x-attempt").unwrap(), number.to_string());
        let expected = format!("v1/Bearer {token}/attempt={number}/3");
        assert_eq!(request.header("x-signature"), Some(expected.as_str()));
    }
}

#[tokio::test]
async fn cancelling_during_a_body_read_or_retry_delay_keeps_only_the_first_attempt() {
    struct Record<'a> {
        headers: &'a Notify,
        decision: &'a Notify,
        started: Vec<usize>,
        responses: Vec<u16>,
        retries: Vec<usize>,
    }

    impl SendHandler for Record<'_> {
        fn before_send(&mut self, number: usize, _: &mut Request) -> Result<(), BoxError> {
            self.started.push(number);
            Ok(())
        }

        fn on_response(&mut self, _: usize, response: &Response) {
            self.responses.push(response.status().as_u16());
            self.headers.notify_one();
        }

        fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
            self.retries.push(attempt.number());
            self.decision.notify_one();
            attempt.wait()
        }
    }

    for stalled in [true, false] {
        let api = Server::start(move |_, _| Reply {
            cut: stalled,
            stall: Duration::from_secs(60),
            ..Reply::new(503).header("retry-after", 10).body("busy")
        })
        .await;
        let client = HttpClient::builder(&api.url, Auth::none())
            .clock(FakeClock::new())
            .build()
            .unwrap();
        let (headers, decision) = (Notify::new(), Notify::new());
        let mut record = Record {
            headers: &headers,
            decision: &decision,
            started: Vec::new(),
            responses: Vec::new(),
            retries: Vec::new(),
        };
        let cancel = if stalled { &headers } else { &decision };
        tokio::select! {
            biased;
            result = client.get("/").send_with_handler(&mut record) => panic!("{result:?}"),
            ready = timeout(Duration::from_secs(3), cancel.notified()) => ready.unwrap(),
        }
        assert_eq!(record.started, [1], "stalled: {stalled}");
        assert_eq!(record.responses, [503], "stalled: {stalled}");
        assert_eq!(record.retries, if stalled { vec![] } else { vec![1] });
        assert_eq!(api.count(), 1);
    }
}

#[tokio::test]
async fn a_lost_connection_is_tried_again_only_if_that_is_safe() {
    for (resend, sent) in [
        (Resend::Never, 1),
        (Resend::IfNotProcessed, 1),
        (Resend::EvenIfProcessed, 2),
    ] {
        let api = Server::start(|_, _| Reply::default()).await;
        let client = HttpClient::builder(&api.url, Auth::bearer(secret("key")))
            .clock(RetryClock::default())
            .max_retries(1)
            .resend(resend)
            .build()
            .unwrap();
        let error = client.post("/").send().await.unwrap_err();
        assert!(error.is_transient(), "{error:?}");
        assert_eq!(api.count(), sent, "{resend:?}");
    }
}

#[tokio::test]
async fn a_refused_connection_is_tried_again_after_the_usual_waits() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", port.local_addr().unwrap());
    drop(port);
    let clock = RetryClock::default();
    let client = HttpClient::builder(url, Auth::none())
        .clock(clock.clone())
        .build()
        .unwrap();
    for (resend, expected) in [
        (Resend::Never, 1),
        (Resend::IfNotProcessed, 3),
        (Resend::EvenIfProcessed, 3),
    ] {
        let mut calls = 0;
        let start = clock.now();
        let error = client
            .post("/private?secret=yes")
            .resend(resend)
            .send_with(|attempt| {
                calls += 1;
                assert_eq!(attempt.number(), calls);
                assert!(
                    attempt.status().is_none()
                        && attempt.headers().is_none()
                        && attempt.body().is_none()
                );
                let Some(Error::Request(cause)) = attempt.error() else {
                    panic!("expected connection failure")
                };
                assert!(cause.is_connect());
                assert_eq!(cause.url().unwrap().path(), "/");
                assert!(cause.url().unwrap().query().is_none());
                attempt.wait()
            })
            .await
            .unwrap_err();
        assert!(error.is_transient(), "{error:?}");
        assert_eq!(calls, expected, "{resend:?}");
        let waited = clock.now() - start;
        if resend == Resend::Never {
            assert!(waited.is_zero());
        } else {
            assert!((1500..=3000).contains(&waited.as_millis()), "{waited:?}");
        }
    }
}

#[tokio::test]
async fn all_retries_are_used_even_if_the_waits_get_long() {
    let api = Server::start(|_, _| Reply::new(503)).await;
    let client = HttpClient::builder(&api.url, Auth::bearer(secret("key")))
        .max_retries(10)
        .max_retry_wait(Duration::from_secs(1100))
        .clock(RetryClock::default())
        .build()
        .unwrap();
    assert_eq!(client.get("/").send().await.unwrap().status(), 503);
    assert_eq!(api.count(), 11);
}

#[tokio::test(start_paused = true)]
async fn a_request_without_an_answer_in_time_is_not_sent_again() {
    for resend in [
        Resend::Never,
        Resend::IfNotProcessed,
        Resend::EvenIfProcessed,
    ] {
        let api = Server::slow().await;
        let request = client(&api.url).get("/").resend(resend);
        let limit = Duration::from_millis(50);
        api.expect_timeout(request.timeout(limit), limit).await;
    }
}

#[tokio::test]
async fn the_client_waits_as_long_as_the_server_asks_up_to_a_limit() {
    let with_clock = |url: &str| {
        let clock = RetryClock::default();
        clock.0.advance(Duration::from_secs(7)).unwrap();
        let tokens = TokenSource::builder(|_| async { Ok(Token::new(secret("t"))) })
            .clock(clock.clone())
            .build();
        (HttpClient::new(url, tokens).unwrap(), clock)
    };

    for (status, header, wait) in [
        (429, "7", 7),
        (503, "Thu, 01 Jan 1970 00:00:20 GMT", 13),
        (401, "5", 5),
        (429, "30", 30),
    ] {
        let api = Server::start(move |_, number| match number {
            1 => Reply::new(status).header("retry-after", header),
            _ => Reply::new(200),
        })
        .await;
        let (client, clock) = with_clock(&api.url);
        let start = clock.now();
        let response = client.get("/").send().await.unwrap();
        assert_eq!(response.status(), 200, "{header}");
        assert_eq!(clock.now() - start, Duration::from_secs(wait), "{header}");
        assert_eq!(api.count(), 2, "{header}");
    }

    // A wait that is too long or that cannot be read is left to the application.
    for (status, header, wait) in [
        (429, "31", Some(31)),
        (401, "120", Some(120)),
        (503, "soon", None),
        (503, "+7", None),
    ] {
        let api = Server::start(move |_, _| Reply::new(status).header("retry-after", header)).await;
        let (client, clock) = with_clock(&api.url);
        let start = clock.now();
        let response = client.get("/").send().await.unwrap();
        assert_eq!(response.status(), status, "{header}");
        let asked = retry_after(response.headers());
        assert_eq!(asked, wait.map(Duration::from_secs), "{header}");
        assert_eq!(clock.now(), start, "{header}");
        assert_eq!(api.count(), 1, "{header}");
    }
}

#[test]
fn retry_after_reads_seconds_and_dates() {
    let read = |text: &str| {
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", HeaderValue::from_str(text).unwrap());
        retry_after(&headers)
    };
    assert_eq!(read("120"), Some(Duration::from_secs(120)));
    assert_eq!(read("Thu, 01 Jan 1970 00:00:00 GMT"), Some(Duration::ZERO));
    let before = SystemTime::now();
    let later = before + Duration::from_secs(100);
    let date = httpdate::fmt_http_date(later);
    let wait = read(&date).unwrap();
    let after = SystemTime::now();
    let rounded = httpdate::parse_http_date(&date).unwrap();
    assert!(wait >= rounded.duration_since(after).unwrap_or_default());
    assert!(wait <= rounded.duration_since(before).unwrap());
    assert_eq!(read("soon"), None);
    assert_eq!(read("-1"), None);
}

#[tokio::test]
async fn a_body_that_cannot_be_copied_is_sent_once() {
    let api = Server::start(|_, _| at_once(401)).await;
    let tokens = TokenSource::builder(|_| async { Ok(Token::new(secret("t"))) }).build();
    let client = HttpClient::new(&api.url, tokens).unwrap();
    let body = RequestBody::wrap(Once(Some(b"part")));
    let request = client.post("/").header("content-length", "4").body(body);
    assert_eq!(request.send().await.unwrap().status(), 401);
    assert_eq!(api.count(), 1);
}

#[tokio::test]
async fn a_stream_installed_by_before_send_is_sent_once() {
    let api = Server::start(|_, _| at_once(503)).await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .before_send(|request| {
            *request.body_mut() = Some(RequestBody::wrap(Once(Some(b"part"))));
            Ok(())
        })
        .build()
        .unwrap();
    let request = client.get("/").header("content-length", "4");
    assert_eq!(request.send().await.unwrap().status(), 503);
    assert_eq!(api.count(), 1);
}

// A body whose length and parts are not known in advance.
struct Once(Option<&'static [u8]>);

impl Body for Once {
    type Data = &'static [u8];
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        Poll::Ready(self.0.take().map(|part| Ok(Frame::data(part))))
    }
}

#[tokio::test]
async fn a_refused_redirect_target_does_not_repeat_a_post() {
    struct Refused(bool);

    impl SendHandler for Refused {
        fn on_response(&mut self, _: usize, _: &Response) {
            panic!("a failed connection has no final response")
        }

        fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
            assert!(!self.0);
            self.0 = true;
            assert!(matches!(attempt.error(), Some(Error::Request(e)) if e.is_connect()));
            assert_eq!(attempt.wait(), None);
            Some(Duration::ZERO)
        }
    }

    let target = TcpSocket::new_v4().unwrap();
    target.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let url = format!("http://{}/result", target.local_addr().unwrap());
    let api = Server::start(move |_, _| Reply::new(303).header("location", &url)).await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .follow_redirects(Policy::limited(3))
        .configure(|http| http.no_proxy().redirect(Policy::none()))
        .clock(RetryClock::default())
        .build()
        .unwrap();

    let post = client.post("/generate").body("hello");
    let mut refused = Refused(false);
    let error = post.send_with_handler(&mut refused).await.unwrap_err();
    assert!(refused.0);
    assert!(matches!(error, Error::Request(e) if e.is_connect()));
    assert_eq!(api.count(), 1);
    assert_eq!(api.received()[0].body, "hello");
    client.get("/generate").send().await.unwrap_err();
    let methods: Vec<_> = api.received().into_iter().map(|r| r.method).collect();
    assert_eq!(methods, ["POST", "GET", "GET", "GET"]);
}

#[tokio::test]
async fn a_redirect_policy_still_allows_retries_before_the_first_connection() {
    let target = TcpSocket::new_v4().unwrap();
    target.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let url = format!("http://{}", target.local_addr().unwrap());
    let client = HttpClient::builder(url, Auth::none())
        .follow_redirects(Policy::limited(3))
        .configure(|http| http.no_proxy())
        .clock(RetryClock::default())
        .build()
        .unwrap();
    let mut calls = 0;
    client
        .post("/orders")
        .send_with(|attempt| {
            calls += 1;
            assert!(matches!(attempt.error(), Some(Error::Request(e)) if e.is_connect()));
            attempt.wait()
        })
        .await
        .unwrap_err();
    assert_eq!(calls, 3);
}

#[tokio::test]
async fn a_redirect_back_to_the_same_url_does_not_repeat_a_post() {
    let api = Server::start(|request, _| match request.method.as_str() {
        "POST" => Reply::new(303).header("location", &request.path),
        _ if request.path == "/orders" => at_once(401),
        _ => at_once(503),
    })
    .await;
    let tokens = TokenSource::builder(|_| async { Ok(Token::new(secret("t"))) }).build();
    let client = HttpClient::builder(&api.url, tokens)
        .follow_redirects(Policy::limited(3))
        .build()
        .unwrap();
    let response = client.post("/orders").send().await.unwrap();
    assert_eq!(response.status(), 401);
    assert_eq!(api.count(), 2);
    let mut calls = 0;
    let response = client
        .post("/busy")
        .send_with(|attempt| {
            calls += 1;
            assert_eq!(attempt.wait(), None);
            (calls < 3).then_some(Duration::ZERO)
        })
        .await
        .unwrap();
    assert_eq!(response.status(), 503);
    assert_eq!(calls, 1);
    assert_eq!(api.count(), 4);
    client
        .post("/busy")
        .resend(Resend::EvenIfProcessed)
        .send()
        .await
        .unwrap();
    assert_eq!(api.count(), 10);
}

#[tokio::test]
async fn a_redirect_only_affects_the_attempt_that_received_it() {
    use std::sync::Arc;

    let arrived = Arc::new(Notify::new());
    let api = Server::start({
        let arrived = Arc::clone(&arrived);
        move |request, _| match (request.method.as_str(), request.path.as_str()) {
            ("GET", _) => {
                arrived.notify_one();
                at_once(503)
            },
            (_, "/direct") => at_once(503),
            _ => Reply::new(303).header("location", &request.path),
        }
    })
    .await;
    let client = HttpClient::builder(&api.url, Auth::none())
        .follow_redirects(Policy::custom(|attempt| match attempt.url().path() {
            "/stop" => attempt.stop(),
            "/error" => attempt.error("declined"),
            _ => attempt.follow(),
        }))
        .status_from_body(|status, _, _| {
            if status.is_redirection() {
                http::StatusCode::SERVICE_UNAVAILABLE
            } else {
                status
            }
        })
        .build()
        .unwrap();
    let retry_once = |attempt: &Attempt<'_>| (attempt.number() == 1).then_some(Duration::ZERO);
    let mut redirected = std::pin::pin!(client.post("/orders").send_with(retry_once));
    tokio::select! {
        biased;
        () = arrived.notified() => {},
        result = &mut redirected => panic!("unexpected response: {result:?}"),
    }
    for (path, sent) in [("/direct", 2), ("/stop", 1), ("/error", 1)] {
        let before = api.count();
        let result = client.post(path).send_with(retry_once).await;
        if path == "/error" {
            assert!(matches!(result, Err(Error::Request(e)) if e.is_redirect()));
        } else {
            assert_eq!(result.unwrap().status(), 503);
        }
        assert_eq!(api.count(), before + sent, "{path}");
    }
    assert_eq!(redirected.await.unwrap().status(), 503);
    assert_eq!(api.count(), 6);
}

#[tokio::test]
async fn the_total_wait_includes_each_retry_after_and_stops_before_exceeding_the_limit() {
    for (limit, sent, total) in [(30, 3, 30), (29, 2, 10), (60, 4, 60)] {
        for observe in [false, true] {
            let api = Server::start(|_, n| Reply::new(503).header("retry-after", n * 10)).await;
            let clock = RetryClock::default();
            let start = clock.now();
            let client = HttpClient::builder(&api.url, Auth::none())
                .clock(clock.clone())
                .max_retries(5)
                .max_retry_wait(Duration::from_secs(limit))
                .build()
                .unwrap();
            let request = client.get("/");
            let response = if observe {
                request
                    .send_with(|attempt| {
                        assert_eq!(attempt.waited(), clock.now() - start);
                        assert_eq!(attempt.wait().is_none(), attempt.number() == sent);
                        attempt.wait()
                    })
                    .await
            } else {
                request.send().await
            }
            .unwrap();
            assert_eq!(response.status(), 503);
            assert_eq!(api.count(), sent, "{limit} {observe}");
            assert_eq!(clock.now() - start, Duration::from_secs(total));
        }
    }
}

#[tokio::test]
async fn the_application_can_retry_a_busy_post_and_stop_on_a_different_request_id() {
    let api = Server::start(|_, n| {
        Reply::new(429)
            .header("retry-after", "invalid")
            .header("x-id", if n == 1 { "mine" } else { "other" })
            .body("busy")
    })
    .await;
    let clock = RetryClock::default();
    let client = HttpClient::builder(&api.url, Auth::none())
        .max_retries(0)
        .max_retry_wait(Duration::ZERO)
        .clock(clock.clone())
        .build()
        .unwrap();
    let id = String::from("mine");
    let mut seen = Vec::new();
    let request = client.post("/").header("x-id", &id);
    let sending = request.send_with(|attempt| {
        assert!(attempt.error().is_none());
        assert_eq!(attempt.wait(), None);
        assert_eq!(attempt.status().unwrap(), 429);
        seen.push((attempt.number(), attempt.waited()));
        (attempt.headers()?["x-id"] == id && attempt.body()? == b"busy")
            .then_some(Duration::from_secs(2))
    });
    fn require_send(_: &impl Send) {}
    require_send(&sending);
    let response = sending.await.unwrap();
    assert_eq!(seen, [(1, Duration::ZERO), (2, Duration::from_secs(2))]);
    assert_eq!(api.count(), 2);
    assert_eq!(response.text().await.unwrap(), "busy");
}

#[tokio::test]
async fn the_application_can_observe_but_not_repeat_a_single_use_request() {
    struct RetryOnce(bool);

    impl SendHandler for RetryOnce {
        fn before_send(&mut self, _: usize, request: &mut Request) -> Result<(), BoxError> {
            if request.url().path() == "/stream" {
                *request.body_mut() = Some(RequestBody::wrap(Once(Some(b"part"))));
            }
            Ok(())
        }

        fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
            assert!(!self.0);
            self.0 = true;
            assert_eq!(attempt.wait(), None);
            Some(Duration::ZERO)
        }
    }

    let api = Server::start(|_, _| at_once(503)).await;
    let client = client(&api.url);
    let stream = RequestBody::wrap(Once(Some(b"part")));
    for request in [
        client.get("/").resend(Resend::Never),
        client.get("/").header("content-length", "4").body(stream),
    ] {
        let mut called = false;
        request
            .send_with(|attempt| {
                assert!(!called);
                called = true;
                assert_eq!(attempt.wait(), None);
                Some(Duration::ZERO)
            })
            .await
            .unwrap();
        assert!(called);
    }
    assert_eq!(api.count(), 2);
    for request in [
        client.get("/").resend(Resend::Never),
        client.get("/stream").header("content-length", "4"),
    ] {
        let mut handler = RetryOnce(false);
        request.send_with_handler(&mut handler).await.unwrap();
        assert!(handler.0);
    }
    assert_eq!(api.count(), 4);
    assert_eq!(api.received()[3].body, "part");
}

#[tokio::test]
async fn duplicate_retry_after_fields_stop_retries() {
    let api = Server::start(|_, _| at_once(503).header("retry-after", 1)).await;
    let response = client(&api.url).get("/").send().await.unwrap();
    assert_eq!(retry_after(response.headers()), None);
    assert_eq!(api.count(), 1);
}
