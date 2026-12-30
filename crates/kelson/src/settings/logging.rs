use std::collections::BTreeMap;
#[cfg(feature = "otlp")]
use std::collections::BTreeSet;

use kelson_config::{Diagnostic, SecretString, Settings, validator::Validate};
use kelson_telemetry::{self as telemetry, Format};
use serde::Deserialize;

#[cfg(feature = "otlp")]
use super::diagnostics::hide_header_name;

#[derive(Deserialize, Validate)]
#[validate(crate = "kelson_config::validator")]
pub struct Logging {
    level: String,
    format: String,
    otlp: Option<String>,
    otlp_protocol: Option<String>,
    otlp_headers: Option<BTreeMap<String, SecretString>>,
    trace_sample_ratio: Option<f64>,
}

impl Logging {
    #[cfg(feature = "otlp")]
    pub fn otlp_enabled(&self) -> bool {
        self.otlp.is_some()
    }

    pub fn set_level(&mut self, level: &str) {
        level.clone_into(&mut self.level);
    }

    // A directive that follows the configured ones wins for its target.
    pub fn add_directive(&mut self, directive: &str) {
        self.level.push(',');
        self.level.push_str(directive);
    }

    pub fn config(self, settings: &Settings, name: &str) -> Result<telemetry::Config, Diagnostic> {
        let format = match self.format.as_str() {
            "pretty" => Format::Pretty,
            "json" => Format::Json,
            _ => {
                return Err(settings.diagnostic(
                    "telemetry",
                    &["format"],
                    "expected pretty or json",
                ));
            },
        };

        let config = telemetry::Config::default()
            .format(format)
            .level(self.level);
        let Some(endpoint) = self.otlp else {
            if self.otlp_protocol.is_some() {
                return Err(settings.diagnostic(
                    "telemetry",
                    &["otlp_protocol"],
                    "requires telemetry.otlp",
                ));
            }

            if self.otlp_headers.is_some() {
                return Err(settings.diagnostic(
                    "telemetry",
                    &["otlp_headers"],
                    "requires telemetry.otlp",
                ));
            }

            if self.trace_sample_ratio.is_some() {
                return Err(settings.diagnostic(
                    "telemetry",
                    &["trace_sample_ratio"],
                    "requires telemetry.otlp",
                ));
            }

            return Ok(config);
        };

        #[cfg(not(feature = "otlp"))]
        {
            let _ = (name, endpoint);

            Err(settings.diagnostic("telemetry", &["otlp"], "enable the kelson otlp feature"))
        }
        #[cfg(feature = "otlp")]
        {
            let mut collector = telemetry::OtlpConfig::new(name, endpoint);
            // Use the protocol names from `OTEL_EXPORTER_OTLP_PROTOCOL`.
            if let Some(protocol) = self.otlp_protocol {
                let protocol = match protocol.as_str() {
                    "grpc" => telemetry::OtlpProtocol::Grpc,
                    "http/protobuf" => telemetry::OtlpProtocol::HttpProtobuf,
                    _ => {
                        return Err(settings.diagnostic(
                            "telemetry",
                            &["otlp_protocol"],
                            "expected grpc or http/protobuf",
                        ));
                    },
                };

                collector = collector.protocol(protocol);
            }

            if let Some(ratio) = self.trace_sample_ratio {
                collector = collector.trace_sample_ratio(ratio);
            }

            // TOML keys are case sensitive, but header names are not.
            let mut names = BTreeSet::new();
            for (header, value) in self.otlp_headers.unwrap_or_default() {
                if !names.insert(header.to_ascii_lowercase()) {
                    return Err(hide_header_name(settings.diagnostic(
                        "telemetry",
                        &["otlp_headers", &header],
                        "header names ignore case, so remove one",
                    )));
                }

                collector = collector.header(header, value.expose_secret());
            }

            Ok(config.otlp(collector))
        }
    }
}
