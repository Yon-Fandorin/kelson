//! Chooses the TLS provider and the operating system's certificate verifier.

use std::sync::Arc;

use rustls::{
    ClientConfig,
    crypto::{CryptoProvider, aws_lc_rs},
};
use rustls_platform_verifier::BuilderVerifierExt;

// Builds the configuration that trusts the certificates of the operating system. It uses the crypto
// provider that the application installed as the process default, and otherwise aws-lc-rs.
pub fn platform_config() -> Result<Arc<ClientConfig>, rustls::Error> {
    let provider = CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(aws_lc_rs::default_provider()));
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth();

    Ok(Arc::new(config))
}
