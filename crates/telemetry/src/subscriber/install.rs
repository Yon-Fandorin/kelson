use std::{io, sync::Arc};

use tracing_subscriber::{
    Layer, Registry,
    filter::{dynamic_filter_fn, filter_fn},
    fmt::layer,
    layer::{Filter as LayerFilter, SubscriberExt},
};

#[cfg(feature = "otlp")]
use super::routing::Export;
use super::{
    app_layers::{BoxedLayer, attach},
    dispatching::after_format,
    filter::Filter,
    routing::publish,
    shared_root::{self, is_shared_root},
    stderr::Stderr,
    stderr_fields::StderrFields,
    whole_event::WholeEvent,
};
#[cfg(feature = "otlp")]
use crate::otlp::Providers;
use crate::{Error, Format};

pub fn install(
    format: Format,
    filter: &Arc<Filter>,
    stderr: Stderr,
    #[cfg(feature = "otlp")] providers: Option<&Arc<Providers>>,
    layers: Vec<BoxedLayer>,
) -> Result<(), Error> {
    let events = move |bytes: &[u8]| stderr.enqueue(bytes);
    // `WholeEvent` sends each event itself, so the layer's own writer discards what it receives.
    let output = layer()
        .with_writer(|| {
            // A filtered event can reach the registry without using the
            // formatter. The writer runs after the layer's buffer is initialized.
            after_format();

            io::sink()
        })
        .with_ansi(false);

    match format {
        Format::Pretty => {
            let output = output
                .pretty()
                .fmt_fields(StderrFields::default())
                .map_event_format(|format| WholeEvent {
                    format,
                    output: events,
                });
            install_output(
                filter,
                #[cfg(feature = "otlp")]
                providers,
                output,
                layers,
            )
        },
        Format::Json => {
            let output = output.json().map_event_format(|format| WholeEvent {
                format,
                output: events,
            });
            install_output(
                filter,
                #[cfg(feature = "otlp")]
                providers,
                output,
                layers,
            )
        },
    }
}

fn install_output(
    filter: &Arc<Filter>,
    #[cfg(feature = "otlp")] providers: Option<&Arc<Providers>>,
    output: impl Layer<Registry> + Send + Sync + 'static,
    layers: Vec<BoxedLayer>,
) -> Result<(), Error> {
    shared_root::register();
    let mut registry = Registry::default();

    // Rebuilding tracing's callsite cache during a level change can cache a
    // thread-local subscriber's decisions for the whole process. Evaluate
    // the active filter dynamically in both configurations.
    #[cfg(feature = "otlp")]
    if let Some(providers) = providers {
        let output_filter = own_filter(Arc::clone(filter));
        let logs = output.and_then(providers.logs()).with_filter(output_filter);
        let export = Export::new(Arc::clone(filter), Arc::clone(providers));
        let outputs = logs.and_then(providers.traces()).boxed();
        let (stack, demand) = attach(&mut registry, outputs, layers, filter);

        return publish(registry.with(stack), demand, Some(export));
    }

    // With application layers, standard error filters on its own.
    if !layers.is_empty() {
        let output = output.with_filter(own_filter(Arc::clone(filter)));
        let (stack, demand) = attach(&mut registry, output.boxed(), layers, filter);

        return publish(
            registry.with(stack),
            demand,
            #[cfg(feature = "otlp")]
            None,
        );
    }

    // The global filter vetoes disabled callsites for enabled! too. Let the
    // shared root pass so the registry stores the output layer's exclusion.
    let active = Arc::clone(filter);
    let filter =
        dynamic_filter_fn(move |metadata, _| is_shared_root(metadata) || active.enables(metadata));
    let visible = filter_fn(|metadata| !is_shared_root(metadata));

    publish(
        registry.with(output.with_filter(visible).and_then(filter)),
        None,
        #[cfg(feature = "otlp")]
        None,
    )
}

// Returns the filter of standard error and exported logs for when they are not the only outputs.
// The shared root stays out of them.
fn own_filter(active: Arc<Filter>) -> impl LayerFilter<Registry> + Send + Sync + 'static {
    dynamic_filter_fn(move |metadata, _| !is_shared_root(metadata) && active.enables(metadata))
}
