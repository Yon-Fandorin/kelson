//! The crypto provider of `wss://` connections. Installing a default provider lasts for the
//! process, so this test has a binary of its own.

#![cfg(test)]

use std::{error::Error as _, time::Duration};

use kelson_websocket::connect;
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use tokio::{net::TcpListener, time::timeout};

#[tokio::test]
async fn uses_the_provider_that_the_application_installed_and_installs_none() {
    timeout(Duration::from_secs(20), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());
        // The server hangs up at once, so no connection succeeds.
        let hang_up = || async {
            listener.accept().await.unwrap();
        };

        let (result, ()) = tokio::join!(connect(url.as_str()), hang_up());
        // Only the failure is checked: without CA certificates the configuration fails before the
        // handshake, with another kind.
        assert!(result.is_err());
        assert!(CryptoProvider::get_default().is_none());

        // No handshake can start with a provider that has no cipher suite.
        let unusable = CryptoProvider {
            cipher_suites: Vec::new(),
            ..aws_lc_rs::default_provider()
        };
        unusable.install_default().unwrap();

        let (result, ()) = tokio::join!(connect(url.as_str()), hang_up());
        let error = result.unwrap_err();
        assert!(!error.is_transient(), "{error:?}");
        assert!(
            error
                .source()
                .unwrap()
                .to_string()
                .contains("cipher suites"),
            "{error:?}"
        );
    })
    .await
    .unwrap();
}
