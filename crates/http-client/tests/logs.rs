//! Checks what reaches the log.
//!
//! The subscriber counts for the whole process, so this test has a binary of its own.

#![cfg(test)]

use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use kelson_http_client::{
    Auth, BoxError, HttpClient, OAuth2, Resend, SecretString, Token, TokenStore,
};
use kelson_time::testkit::FakeClock;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tracing::subscriber::set_global_default;
use tracing_subscriber::{fmt::layer, layer::SubscriberExt, registry};

const SECRET: &str = "hunter2";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Answers the requests in order and closes the connection after each.
async fn serve(answers: &'static [&'static str]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        for answer in answers {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 10_000];
            let _ = stream.read(&mut request).await.unwrap();
            let (status, body) = answer.split_once(' ').unwrap();
            let head = format!("HTTP/1.1 {status} -\r\nconnection: close\r\nretry-after: 0\r\n");
            let text = format!("{head}content-length: {}\r\n\r\n{body}", body.len());
            stream.write_all(text.as_bytes()).await.unwrap();
        }
    });
    url
}

// Fails to save, with an error that quotes what it could not write.
struct Failing;

impl TokenStore for Failing {
    async fn load(&self) -> Result<Option<Token>, BoxError> {
        let mut token = Token::new(SECRET.to_owned().try_into()?);
        token.refresh_token = Some(SECRET.to_owned().try_into()?);
        token.expires_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(20));
        Ok(Some(token))
    }

    async fn save(&self, _: Option<&Token>) -> Result<(), BoxError> {
        Err(format!("cannot write {SECRET}").into())
    }
}

#[tokio::test]
async fn neither_secrets_nor_the_text_of_servers_and_stores_is_logged() {
    let log = Log::default();
    let writer = log.clone();
    // Another crate in the build can turn colors on, which would split the text below.
    let subscriber = registry().with(layer().with_ansi(false).with_writer(move || writer.clone()));
    set_global_default(subscriber).unwrap();
    let secret = || SecretString::try_from(SECRET.to_owned()).unwrap();

    let auth = serve(&[
        r#"503 {"error":"hunter2","error_description":"hunter2"}"#,
        r#"200 {"access_token":"hunter2","refresh_token":"hunter2","expires_in":3600}"#,
    ])
    .await;
    let api = serve(&["503 hunter2", "200 hunter2", "200 hunter2"]).await;
    let clock = FakeClock::new();
    let tokens = OAuth2::new(auth, "app")
        .client_secret(secret())
        .clock(clock.clone())
        .signed_in(Failing)
        .build();
    let client = HttpClient::builder(api, tokens.clone())
        .secret_header("x-app-key", secret())
        .status_from_body(|status, _, _| status)
        .max_response_bytes(1000)
        .build()
        .unwrap();
    for _ in 0..2 {
        // The body and the query carry secrets too.
        let request = client
            .post("/orders/hunter2")
            .query(&[("key", SECRET)])
            .json(&[SECRET])
            .resend(Resend::EvenIfProcessed);
        let response = request.send().await.unwrap();
        assert_eq!(response.text().await.unwrap(), SECRET);
        // The first renewal fails while the old token still works, and the second one succeeds.
        clock.advance(Duration::from_secs(11)).unwrap();
        tokens.token().await.unwrap();
    }
    let refused = HttpClient::new("http://127.0.0.1:1", Auth::bearer(secret())).unwrap();
    let request = refused.post("/hunter2").json(&[SECRET]);
    let error = request.send().await.unwrap_err();
    assert!(!format!("{error:?}").contains(SECRET), "{error:?}");

    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for expected in [
        "cannot renew the token; using the old one for now status=503",
        "cannot save the new token",
        "sending the request again status=503",
        // The libraries below log as well, down to TRACE.
        "TRACE",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains(SECRET), "{text}");
}
