//! Installs the subscriber and starts optional OTLP export.

use std::sync::Arc;
#[cfg(feature = "otlp")]
use std::{panic, thread};

use tracing_subscriber::{Layer, Registry};

use crate::{
    Config, Error, Handle,
    config::ValidatedConfig,
    handle::create_handle,
    subscriber::{self, BoxedLayer, Stderr},
};
#[cfg(feature = "otlp")]
use crate::{
    Format,
    error::otlp_setup,
    otlp::{Providers, ValidatedOtlp},
    subscriber::Filter,
};

/// Installs a global tracing subscriber and returns a handle for level changes.
///
/// With OTLP configured, this waits for local setup on a separate thread.
/// Call it with `spawn_blocking` in Tokio and retain the returned handle.
/// The collector need not be reachable at startup.
///
/// # Errors
///
/// Invalid OTLP settings, conflicting environment variables or local setup
/// failures return an error before installation. Fix the input and retry.
/// Returns [`Error::InvalidLevel`] before installation if the filter is invalid.
/// Returns [`Error::AlreadyInitialized`] if another caller has already installed
/// a global subscriber. The existing subscriber stays in place.
/// Returns [`Error::StderrSetup`] if the thread that writes standard error
/// cannot start.
pub fn init(config: Config) -> Result<Handle, Error> {
    init_layers(config, Vec::new())
}

/// Installs the subscriber as [`init`] does and also passes spans and events to `layers`.
///
/// Each layer in the list filters for itself. [`Config::level`] and [`Handle::set_level`] cover
/// standard error and exported logs only. Without a filter of its own, such as one from
/// [`Layer::with_filter`], a layer receives every level, including `TRACE` events of
/// dependencies. Its `enabled` and `event_enabled` answers count for that layer only. Its
/// `register_callsite` answer filters nothing, so it must reject in `enabled`.
///
/// ```no_run
/// use std::{fs::File, sync::Arc};
///
/// use kelson_telemetry::{
///     Config, init_with,
///     tracing_subscriber::{Layer, filter::LevelFilter, fmt},
/// };
///
/// let file = Arc::new(File::create("shop.log")?);
/// let layer = fmt::layer()
///     .json()
///     .with_writer(file)
///     .with_filter(LevelFilter::DEBUG);
/// let handle = init_with(Config::default(), [layer.boxed()])?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # What a layer must handle
///
/// - It runs on the thread that logs. Hand slow output to another thread.
/// - A panic in a layer reaches the code that logged. Before calling `on_event`, the subscriber
///   tries to queue events that pass the standard error filter. A full queue drops the event. If a
///   layer panics on the startup warning about unencrypted headers, `init_with` still returns the
///   handle.
/// - Events that it emits while handling an event, a new span or new field values are dropped. If
///   it sends logs from another thread, for example over HTTP, filter out what that thread logs, or
///   each batch creates more to send.
/// - The subscriber lives as long as the process, so the layer is never dropped. Keep whatever must
///   flush outside it and drop that before the process exits.
/// - `ErrorLayer` from `tracing-error` does not work, nor do other layers that code looks up
///   through the subscriber.
///
/// To send to an OpenTelemetry collector, configure OTLP instead of adding a layer. With OTLP
/// configured, a `tracing-opentelemetry` layer panics when a span is created.
///
/// # Errors
///
/// Returns the errors of [`init`].
///
/// # Panics
///
/// `tracing-subscriber` supports at most 64 per-layer filters, counting the ones this crate
/// uses. With too many, this panics, or returns `Error::OtlpSetup` when OTLP is configured. Each
/// layer takes one, besides any that it uses itself.
pub fn init_with(
    config: Config,
    layers: impl IntoIterator<Item = Box<dyn Layer<Registry> + Send + Sync>>,
) -> Result<Handle, Error> {
    init_layers(config, layers.into_iter().collect())
}

fn init_layers(config: Config, layers: Vec<BoxedLayer>) -> Result<Handle, Error> {
    let config = ValidatedConfig::try_from(config)?;
    let filter = Arc::new(config.filter);
    let stderr = Stderr::start().map_err(|source| Error::StderrSetup { source })?;

    #[cfg(feature = "otlp")]
    if let Some(settings) = config.otlp {
        // Build the blocking HTTP client or the gRPC runtime outside the caller's async runtime.
        return thread::Builder::new()
            .spawn(move || init_exporting(config.format, filter, stderr, settings, layers))
            .map_err(|source| otlp_setup("worker", source))?
            .join()
            .map_err(|_| Error::OtlpSetup {
                component: "worker",
                source: None,
            })?;
    }

    subscriber::install(
        config.format,
        &filter,
        stderr.clone(),
        #[cfg(feature = "otlp")]
        None,
        layers,
    )?;

    Ok(create_handle(
        filter,
        stderr,
        #[cfg(feature = "otlp")]
        None,
    ))
}

#[cfg(feature = "otlp")]
fn init_exporting(
    format: Format,
    filter: Arc<Filter>,
    stderr: Stderr,
    settings: ValidatedOtlp,
    layers: Vec<BoxedLayer>,
) -> Result<Handle, Error> {
    let exposed = settings.exposes_headers;
    let providers = Arc::new(Providers::new(settings)?);
    if let Err(error) =
        subscriber::install(format, &filter, stderr.clone(), Some(&providers), layers)
    {
        let _ = providers.shutdown();

        return Err(error);
    }

    if exposed {
        // Installation is irreversible. A layer that panics on this warning must not leave the
        // caller without the handle needed for shutdown.
        let _ = panic::catch_unwind(|| {
            tracing::warn!(
                target: subscriber::DIAGNOSTICS,
                "OTLP headers are sent unencrypted over plain HTTP"
            );
        });
    }

    Ok(create_handle(filter, stderr, Some(providers)))
}
