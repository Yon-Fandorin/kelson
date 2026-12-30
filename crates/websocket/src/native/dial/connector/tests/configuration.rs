//! Tests failures while building or applying the client TLS configuration.

use std::sync::Arc;

use tokio::{net::TcpListener, time::timeout};

use super::{
    super::{Connector, tls::ConfigSource},
    tls_support::{TEST_LIMIT, lasting_tls_failure, test_ca_config},
};
use crate::WebSocketError;

#[tokio::test]
async fn a_configuration_that_cannot_be_built_is_a_lasting_failure() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());
        // The operating system verifier returns this error when it finds no certificates.
        let settings = Connector {
            tls_config: Some(ConfigSource::Builder(|| {
                Err(rustls::Error::General("no CA certificates".to_owned()))
            })),
            ..Connector::default()
        };

        let error = settings.connect(url).await.unwrap_err();

        assert!(
            matches!(lasting_tls_failure(&error), rustls::Error::General(_)),
            "{error:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_handshake_that_cannot_start_is_a_lasting_failure() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());
        // rustls accepts this setting in a configuration and refuses it only when a connection
        // starts.
        let settings = Connector {
            tls_config: Some(ConfigSource::Builder(|| {
                let mut config = test_ca_config()?;
                config.max_fragment_size = Some(1);

                Ok(Arc::new(config))
            })),
            ..Connector::default()
        };

        let error = settings.connect(url).await.unwrap_err();

        assert!(
            matches!(
                lasting_tls_failure(&error),
                rustls::Error::BadMaxFragmentSize
            ),
            "{error:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_panic_while_the_configuration_is_built_is_a_lasting_failure() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());
        let settings = Connector {
            tls_config: Some(ConfigSource::Builder(|| panic!("secret panic text"))),
            ..Connector::default()
        };

        let error = settings.connect(url).await.unwrap_err();

        assert!(matches!(error, WebSocketError::Connect(_)), "{error:?}");
        assert!(!error.is_transient(), "{error:?}");
        let shown = format!("{error}\n{error:?}");
        assert!(!shown.contains("secret panic text"), "{shown}");
    })
    .await
    .unwrap();
}
