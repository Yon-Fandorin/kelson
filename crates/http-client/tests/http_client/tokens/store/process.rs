//! Checks that two processes can share a rotating refresh token.

use std::{
    env,
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    process::Command,
    str,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use kelson_fs::{FileLock, LockMode, read_private_if_exists, write_private};
use kelson_http_client::{BoxError, OAuth2, Token, TokenStore};
use kelson_time::testkit::FakeClock;
use tokio::{
    sync::Notify,
    time::{sleep, timeout},
};

use super::{access, rotating, used};
use crate::support::token;

const POLL: Duration = Duration::from_millis(10);
const LIMIT: Duration = Duration::from_secs(30);

struct TokenFile {
    dir: PathBuf,
    saving: Option<Arc<Notify>>,
}

impl TokenStore for TokenFile {
    async fn lock(&self) -> Result<impl Send + 'static, BoxError> {
        let path = self.dir.join("token.lock");
        let mut waiting = false;
        loop {
            match FileLock::try_acquire(&path, LockMode::Exclusive) {
                Err(TryLockError::WouldBlock) => {
                    if !waiting {
                        File::create_new(self.dir.join("waiting"))?;
                        waiting = true;
                    }
                    sleep(POLL).await;
                },
                result => return Ok(result?),
            }
        }
    }

    async fn load(&self) -> Result<Option<Token>, BoxError> {
        let Some(json) = read_private_if_exists(self.dir.join("token.json"), 64 * 1024)? else {
            return Ok(None);
        };
        Ok(Some(Token::from_json(str::from_utf8(&json)?)?))
    }

    async fn save(&self, token: Option<&Token>) -> Result<(), BoxError> {
        // Keep the old token on disk until the child actually contends for the lock.
        let saving = self.saving.as_ref().ok_or("unexpected child renewal")?;
        saving.notify_one();
        while !self.dir.join("waiting").try_exists()? {
            sleep(POLL).await;
        }
        let token = token.ok_or("unexpected sign-out")?;
        write_private(self.dir.join("token.json"), token.expose_json())?;
        Ok(())
    }
}

#[tokio::test]
async fn two_processes_renew_once() {
    const ENDPOINT: &str = "KELSON_HTTP_CLIENT_TEST_TOKEN_ENDPOINT";

    if let Ok(url) = env::var(ENDPOINT)
        && Path::new(".kelson-token-test").is_file()
    {
        let store = TokenFile {
            dir: env::current_dir().unwrap(),
            saving: None,
        };
        let tokens = OAuth2::new(url, "app")
            .clock(FakeClock::new())
            .signed_in(store)
            .build();
        let renewed = timeout(LIMIT, tokens.token()).await.unwrap().unwrap();
        assert_eq!(access(&renewed), "a2");
        assert_eq!(renewed.refresh_token.unwrap().expose_secret(), "r2");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    File::create_new(dir.path().join(".kelson-token-test")).unwrap();
    let mut old = token("a1", "r1");
    old.expires_at = Some(UNIX_EPOCH);
    write_private(dir.path().join("token.json"), old.expose_json()).unwrap();

    let server = rotating().await;
    let saving = Arc::new(Notify::new());
    let store = TokenFile {
        dir: dir.path().into(),
        saving: Some(Arc::clone(&saving)),
    };
    let tokens = OAuth2::new(&server.url, "app")
        .clock(FakeClock::new())
        .signed_in(store)
        .build();
    let renewal = tokio::spawn(async move { tokens.token().await });
    timeout(LIMIT, saving.notified()).await.unwrap();

    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "tokens::store::process::two_processes_renew_once",
        ])
        .current_dir(dir.path())
        .env(ENDPOINT, &server.url)
        .spawn()
        .unwrap();
    let wait = async {
        while child.try_wait().unwrap().is_none() {
            sleep(POLL).await;
        }
    };
    if timeout(LIMIT, wait).await.is_err() {
        let _ = child.kill();
        child.wait().unwrap();
        panic!("the child did not finish the renewal");
    }

    assert!(child.wait().unwrap().success());
    assert_eq!(used(&server), ["r1"]);
    assert!(dir.path().join("waiting").is_file());
    assert_eq!(access(&renewal.await.unwrap().unwrap()), "a2");
}
