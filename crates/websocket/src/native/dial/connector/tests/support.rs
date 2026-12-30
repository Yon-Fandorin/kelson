//! Provides connection settings shared by the TLS tests.

use std::sync::Arc;

use super::{super::Connector, tls_support::test_ca_config};

// Returns settings that make `wss://` connections trust the test CA.
pub fn trusting_test_ca() -> Connector {
    Connector::default().tls_config(Arc::new(test_ca_config().unwrap()))
}
