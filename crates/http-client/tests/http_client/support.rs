//! An HTTP/1.1 server that answers with a function, and stores to test with.

use std::{
    collections::HashMap,
    fmt::Write,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use kelson_http_client::{BoxError, Error, RequestBuilder, SecretString, Token, TokenStore};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::{Mutex as AsyncMutex, OwnedMutexGuard},
    task::yield_now,
    time::{Instant, sleep},
};

#[derive(Clone, Debug)]
pub struct Received {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Received {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut values = self.headers.iter().filter(|(n, _)| n == name);
        let value = values.next().map(|(_, value)| &**value);
        assert!(values.next().is_none(), "{name} was sent twice");
        value
    }

    pub fn form(&self) -> HashMap<String, String> {
        form_urlencoded::parse(self.body.as_bytes())
            .into_owned()
            .collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub delay: Duration,
    // Closes the connection after the headers and half of the body.
    pub cut: bool,
    // Waits this long before it does so.
    pub stall: Duration,
}

impl Reply {
    pub fn new(status: u16) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    pub fn json(body: impl ToString) -> Self {
        Self::new(200).body(body.to_string())
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    pub fn header(mut self, name: &str, value: impl ToString) -> Self {
        self.headers.push((name.into(), value.to_string()));
        self
    }

    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

pub struct Server {
    pub url: String,
    received: Arc<Mutex<Vec<Received>>>,
}

impl Server {
    pub async fn slow() -> Self {
        Self::start(|_, _| Reply::new(200).delay(Duration::from_secs(60))).await
    }

    // Answers the request with the number that the function receives, counted from 1.
    pub async fn start(answer: impl Fn(&Received, usize) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(Vec::new()));
        let answer = Arc::new(answer);

        let log = Arc::clone(&received);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (log, answer) = (Arc::clone(&log), Arc::clone(&answer));
                tokio::spawn(async move {
                    let _ = serve(stream, &log, &*answer).await;
                });
            }
        });

        Self { url, received }
    }

    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    pub fn count(&self) -> usize {
        self.received.lock().unwrap().len()
    }

    // Keep paused Tokio time from advancing during socket I/O until the server has the request.
    pub async fn expect_timeout(&self, request: RequestBuilder, after: Duration) {
        let before = self.count();
        let start = Instant::now();
        let sending = request.send();
        tokio::pin!(sending);
        let result = tokio::select! {
            result = &mut sending => result,
            () = async {
                while self.count() == before {
                    yield_now().await;
                }
            } => sending.await,
        };
        let error = result.unwrap_err();
        assert!(
            matches!(&error, Error::Request(e) if e.is_timeout()),
            "{error:?}"
        );
        assert!(error.is_transient(), "{error:?}");
        assert_eq!(start.elapsed(), after);
        assert_eq!(self.count(), before + 1);
    }
}

pub async fn serve(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    log: &Mutex<Vec<Received>>,
    answer: &(impl Fn(&Received, usize) -> Reply + ?Sized),
) -> io::Result<()> {
    let mut stream = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let mut first = line.split_whitespace();
        let method = first.next().unwrap_or_default().to_owned();
        let path = first.next().unwrap_or_default().to_owned();

        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            stream.read_line(&mut line).await?;
            let Some((name, value)) = line.trim_end().split_once(':') else {
                break;
            };
            headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
        }

        let length = headers
            .iter()
            .find(|(name, _)| name == "content-length")
            .map_or(0, |(_, value)| value.parse().unwrap());
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await?;

        let request = Received {
            method,
            path,
            headers,
            body: String::from_utf8(body).unwrap(),
        };
        let reply = {
            let mut log = log.lock().unwrap();
            log.push(request.clone());
            answer(&request, log.len())
        };
        sleep(reply.delay).await;
        // Status 0 means no answer at all.
        if reply.status == 0 {
            return Ok(());
        }

        let mut head = format!("HTTP/1.1 {} -\r\n", reply.status);
        for (name, value) in &reply.headers {
            write!(head, "{name}: {value}\r\n").unwrap();
        }
        write!(head, "content-length: {}\r\n\r\n", reply.body.len()).unwrap();
        stream.write_all(head.as_bytes()).await?;
        if reply.cut {
            let half = &reply.body.as_bytes()[..reply.body.len() / 2];
            stream.write_all(half).await?;
            stream.flush().await?;
            sleep(reply.stall).await;
            return Ok(());
        }
        stream.write_all(reply.body.as_bytes()).await?;
        stream.flush().await?;
    }
}

pub fn secret(text: &str) -> SecretString {
    text.try_into().unwrap()
}

pub fn token(access: &str, refresh: &str) -> Token {
    let mut token = Token::new(secret(access));
    token.refresh_token = Some(secret(refresh));
    token
}

// Runs the calls at once and returns their results in order.
pub async fn at_once<F>(count: usize, call: impl Fn() -> F) -> Vec<F::Output>
where
    F: Future<Output: Send> + Send + 'static,
{
    let calls: Vec<_> = (0..count).map(|_| tokio::spawn(call())).collect();
    let mut results = Vec::new();
    for call in calls {
        results.push(call.await.unwrap());
    }
    results
}

#[derive(Clone, Default)]
pub struct MemoryStore {
    saved: Arc<Mutex<Option<String>>>,
    // Only a store with a lock keeps other sources out.
    lock: Option<Arc<AsyncMutex<()>>>,
    saving: Duration,
    failures: Arc<AtomicUsize>,
}

impl MemoryStore {
    pub fn with(token: &Token) -> Self {
        let store = Self::default();
        *store.saved.lock().unwrap() = Some(token.expose_json());
        store
    }

    pub fn locking(mut self) -> Self {
        self.lock = Some(Arc::default());
        self
    }

    pub fn saving_takes(mut self, time: Duration) -> Self {
        self.saving = time;
        self
    }

    pub fn fail_saves(&self, count: usize) {
        self.failures.store(count, Ordering::SeqCst);
    }

    // Saves without telling a source, as another process does.
    pub fn put(&self, token: Option<&Token>) {
        *self.saved.lock().unwrap() = token.map(Token::expose_json);
    }

    pub fn access(&self) -> Option<String> {
        let saved = self.saved.lock().unwrap();
        let token = Token::from_json(saved.as_deref()?).unwrap();
        Some(token.access_token.expose_secret().to_owned())
    }
}

impl TokenStore for MemoryStore {
    async fn load(&self) -> Result<Option<Token>, BoxError> {
        let saved = self.saved.lock().unwrap().clone();
        Ok(saved.as_deref().map(Token::from_json).transpose()?)
    }

    async fn save(&self, token: Option<&Token>) -> Result<(), BoxError> {
        sleep(self.saving).await;
        if self
            .failures
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            return Err("disk full".into());
        }
        self.put(token);
        Ok(())
    }

    async fn lock(&self) -> Result<impl Send + 'static, BoxError> {
        Ok(match &self.lock {
            Some(lock) => Some(Arc::clone(lock).lock_owned().await),
            None => None::<OwnedMutexGuard<()>>,
        })
    }
}
