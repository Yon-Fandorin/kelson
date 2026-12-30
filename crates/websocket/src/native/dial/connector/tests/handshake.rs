//! Distinguishes TLS certificate and protocol failures from a lost connection.

use rustls::{
    CertificateError,
    version::{TLS12, TLS13},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy, sink},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

use super::{
    support::trusting_test_ca,
    tls_support::{
        OTHER_NAME, TEST_LIMIT, accept_tls, lasting_tls_failure, mutual_server_config,
        server_config,
    },
};
use crate::WebSocketError;

#[tokio::test]
async fn refuses_a_certificate_for_another_name() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        for host in ["localhost", "127.0.0.1"] {
            let url = format!("wss://{host}:{port}/");
            let (result, _) = tokio::join!(
                trusting_test_ca().connect(url),
                accept_tls(&listener, server_config(OTHER_NAME))
            );

            let error = result.unwrap_err();
            assert!(
                matches!(
                    lasting_tls_failure(&error),
                    rustls::Error::InvalidCertificate(
                        CertificateError::NotValidForName
                            | CertificateError::NotValidForNameContext { .. }
                    )
                ),
                "{host}: {error:?}"
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_server_that_does_not_speak_tls_is_a_lasting_failure() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());
        let answer = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.read_u8().await.unwrap();
            stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();

            // Closing with unread input would reset the connection.
            stream
        };

        let (result, _stream) = tokio::join!(trusting_test_ca().connect(url), answer);

        let error = result.unwrap_err();
        assert!(
            matches!(
                lasting_tls_failure(&error),
                rustls::Error::InvalidMessage(_)
            ),
            "{error:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_connection_lost_during_the_handshake_is_unavailable() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());

        // The server closes before it answers, or in the middle of its first record.
        for answer in [&b""[..], &[0x16, 0x03, 0x03, 0x00, 0x7a, 0x02]] {
            let close = async {
                let (mut stream, _) = listener.accept().await.unwrap();
                stream.read_u8().await.unwrap();
                stream.write_all(answer).await.unwrap();
                stream.shutdown().await.unwrap();
                drain(stream).await;
            };

            let (result, ()) = tokio::join!(trusting_test_ca().connect(url.as_str()), close);

            let error = result.unwrap_err();
            assert!(matches!(error, WebSocketError::Connect(_)), "{error:?}");
            assert!(error.is_transient(), "{error:?}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_server_that_wants_a_client_certificate_is_a_lasting_failure() {
    timeout(TEST_LIMIT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/", listener.local_addr().unwrap());

        // With TLS 1.3 the client finishes the handshake first and learns of the refusal
        // during the upgrade.
        for version in [&TLS12, &TLS13] {
            let refuse = async {
                let (stream, _) = listener.accept().await.unwrap();
                let accepted = TlsAcceptor::from(mutual_server_config(version))
                    .accept(stream)
                    .into_fallible()
                    .await;
                let Err((_, stream)) = accepted else {
                    panic!("accepted a client without a certificate")
                };

                drain(stream).await;
            };

            let (result, ()) = tokio::join!(trusting_test_ca().connect(url.as_str()), refuse);

            let error = result.unwrap_err();
            assert!(
                matches!(lasting_tls_failure(&error), rustls::Error::AlertReceived(_)),
                "{version:?}: {error:?}"
            );
        }
    })
    .await
    .unwrap();
}

// Reads until the peer closes, so that closing this end does not reset the connection before the
// peer has read what was sent.
async fn drain(mut stream: TcpStream) {
    // A reset from the peer ends the input as well.
    let _ = copy(&mut stream, &mut sink()).await;
}
