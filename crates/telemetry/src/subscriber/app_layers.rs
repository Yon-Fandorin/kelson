//! Adds the application's layers to the subscriber, each filtering only what it receives itself.

use std::sync::Arc;

use tracing_core::{
    Event, Metadata,
    dispatcher::Dispatch,
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use tracing_subscriber::{
    Layer, Registry,
    layer::{Context, Filter as LayerFilter},
};

use super::{filter::Filter, shared_root::is_shared_root};

// Application layers can have different types in the same list.
pub type BoxedLayer = Box<dyn Layer<Registry> + Send + Sync>;

type Shared = Arc<dyn Layer<Registry> + Send + Sync>;

// With a filter per layer, the registry cannot say whether any output wants an event.
// Routing checks the standard error filter and each layer's level hint instead.
pub struct Demand {
    output: Arc<Filter>,
    layers: Vec<Shared>,
}

// The per-layer filter of one application layer, which gives the layer's own `enabled` answer.
struct Ask(Shared);

// The application layer itself. It leaves `enabled` out, so that the layer cannot turn a span or
// event off for the others.
struct Forward(Shared);

// Adds `layers` to `stack`, which `registry` receives next. Returns no demand without layers.
pub fn attach(
    registry: &mut Registry,
    stack: BoxedLayer,
    layers: Vec<BoxedLayer>,
    output: &Arc<Filter>,
) -> (BoxedLayer, Option<Demand>) {
    if layers.is_empty() {
        return (stack, None);
    }

    let mut shared = Vec::with_capacity(layers.len());
    let mut filtered = Vec::with_capacity(layers.len());
    for mut layer in layers {
        // The layer registers its own per-layer filters here. `Forward` cannot pass `on_layer` on
        // to a shared layer.
        layer.on_layer(registry);
        let layer = Shared::from(layer);
        filtered.push(Forward(Arc::clone(&layer)).with_filter(Ask(Arc::clone(&layer))));
        shared.push(layer);
    }

    let demand = Demand {
        output: Arc::clone(output),
        layers: shared,
    };

    // The outputs receive an event before any application layer does, so a panic in a layer's
    // `on_event` does not cost them the event.
    (stack.and_then(filtered).boxed(), Some(demand))
}

impl Demand {
    // Returns whether standard error or a layer may want `metadata`. A layer without a level
    // hint may want every level.
    pub fn includes(&self, metadata: &Metadata<'_>) -> bool {
        self.output.enables(metadata)
            || self.layers.iter().any(|layer| {
                layer
                    .max_level_hint()
                    .is_none_or(|max| *metadata.level() <= max)
            })
    }
}

impl LayerFilter<Registry> for Ask {
    fn enabled(&self, metadata: &Metadata<'_>, ctx: &Context<'_, Registry>) -> bool {
        !is_shared_root(metadata) && self.0.enabled(metadata, ctx.clone())
    }

    fn callsite_enabled(&self, metadata: &'static Metadata<'static>) -> Interest {
        // A layer may set up state for the callsite here. `enabled` still decides each time.
        if !is_shared_root(metadata) {
            self.0.register_callsite(metadata);
        }

        Interest::sometimes()
    }
}

// The registry never changes a span's ID, so `on_id_change` has nothing to pass on.
impl Layer<Registry> for Forward {
    fn on_register_dispatch(&self, dispatch: &Dispatch) {
        self.0.on_register_dispatch(dispatch);
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, Registry>) {
        self.0.on_new_span(attrs, id, ctx);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, Registry>) {
        self.0.on_record(id, values, ctx);
    }

    fn on_follows_from(&self, id: &Id, follows: &Id, ctx: Context<'_, Registry>) {
        self.0.on_follows_from(id, follows, ctx);
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, Registry>) {
        // Asked here, where an answer of `false` costs only this layer the event.
        if self.0.event_enabled(event, ctx.clone()) {
            self.0.on_event(event, ctx);
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, Registry>) {
        self.0.on_enter(id, ctx);
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, Registry>) {
        self.0.on_exit(id, ctx);
    }

    fn on_close(&self, id: Id, ctx: Context<'_, Registry>) {
        self.0.on_close(id, ctx);
    }
}
