//! Checks what a client without TLS says about HTTPS. Run with `--no-default-features`.

#![cfg(all(test, not(feature = "rustls")))]

use kelson_http_client::{Auth, Error, HttpClient, OAuth2, reqwest};

#[tokio::test]
async fn an_https_address_is_refused_when_the_client_is_built() {
    let url = "https://api.example.com";
    HttpClient::new("http://api.example.com", Auth::none()).unwrap();
    // A client of the application may have TLS from elsewhere.
    let http = reqwest::Client::new();
    let client = HttpClient::builder(url, Auth::none()).reqwest(http);
    client.build().unwrap();

    let builder = HttpClient::builder(url, Auth::none());
    let configured = HttpClient::builder(url, Auth::none()).configure(|http| http);
    for client in [builder, configured] {
        let error = client.build().unwrap_err();
        assert!(matches!(error, Error::Setup(_)), "{error:?}");
    }

    let oauth = OAuth2::new("https://auth.example.com", "app");
    let error = oauth.client_credentials().build().token().await;
    let error = error.unwrap_err();
    assert!(matches!(error, Error::Token(_)), "{error:?}");
    assert!(!error.is_transient(), "{error:?}");
}
