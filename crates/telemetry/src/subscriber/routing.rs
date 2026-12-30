use std::sync::OnceLock;
#[cfg(feature = "otlp")]
use std::sync::{Arc, Mutex, PoisonError};

use tracing::subscriber::set_global_default;
use tracing_core::{
    Event, Metadata, Subscriber,
    dispatcher::{self, Dispatch, WeakDispatch},
    span,
    subscriber::Interest,
};
use tracing_log::NormalizeEvent;

use super::{
    app_layers::Demand,
    dispatching::{DispatchGuard, is_dispatching},
    shared_root,
};
#[cfg(feature = "otlp")]
use super::{dispatching::after_context, filter::Filter};
use crate::Error;
#[cfg(feature = "otlp")]
use crate::otlp::Providers;

// Per-layer filters store their decisions in thread-local state. An event
// inside a field expression can overwrite that state before dispatch.
// Routing evaluates the per-layer filters at dispatch after the fields are ready.
struct Routing<S> {
    inner: S,
    owner: OnceLock<WeakDispatch>,
    suppressed: span::Id,
    // What the outputs may want, when the application added layers.
    demand: Option<Demand>,
    #[cfg(feature = "otlp")]
    export: Option<Export>,
}

#[cfg(feature = "otlp")]
pub struct Export {
    links: Mutex<()>,
    filter: Arc<Filter>,
    providers: Arc<Providers>,
}

#[cfg(feature = "otlp")]
impl Export {
    pub fn new(filter: Arc<Filter>, providers: Arc<Providers>) -> Self {
        Self {
            links: Mutex::new(()),
            filter,
            providers,
        }
    }
}

pub fn publish(
    inner: impl Subscriber + Send + Sync + 'static,
    demand: Option<Demand>,
    #[cfg(feature = "otlp")] export: Option<Export>,
) -> Result<(), Error> {
    // Direct span constructors need an ID even during field handling. They share
    // this empty root when they reenter during field handling or when the level
    // filters reject them without OTLP configured. The root stays alive for the
    // lifetime of the subscriber. Reusing it during field handling avoids locking
    // the parent again and overwriting the outer dispatch's per-layer filter decisions.
    let metadata = &shared_root::METADATA;
    let empty = metadata.fields().value_set(&[]);

    // Evaluate the per-layer filters so `new_span` stores their decisions with
    // the root. The stored exclusion keeps the root out of standard error.
    inner.enabled(metadata);
    let suppressed = inner.new_span(&span::Attributes::new_root(metadata, &empty));

    let subscriber = Routing {
        inner,
        owner: OnceLock::new(),
        suppressed,
        demand,
        #[cfg(feature = "otlp")]
        export,
    };

    set_global_default(subscriber).map_err(|_| Error::AlreadyInitialized)
}

impl<S: Subscriber> Subscriber for Routing<S> {
    fn on_register_dispatch(&self, dispatch: &Dispatch) {
        let _ = self.owner.set(dispatch.downgrade());
        self.inner.on_register_dispatch(dispatch);
    }

    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        self.inner.register_callsite(metadata);

        Interest::sometimes()
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        if is_dispatching() {
            return false;
        }

        #[cfg(feature = "otlp")]
        if let Some(export) = &self.export {
            return metadata.is_span()
                || export.providers.counts(metadata)
                || match &self.demand {
                    Some(demand) => demand.includes(metadata),
                    None => export.filter.enables(metadata),
                };
        }

        match &self.demand {
            Some(demand) => demand.includes(metadata),
            None => self.inner.enabled(metadata),
        }
    }

    fn new_span(&self, attrs: &span::Attributes<'_>) -> span::Id {
        if is_dispatching() {
            return self.inner.clone_span(&self.suppressed);
        }

        let _guard = DispatchGuard::enter();
        #[cfg(feature = "otlp")]
        if self.export.is_some() {
            self.inner.enabled(attrs.metadata());
            let id = self.inner.new_span(attrs);
            after_context();

            return id;
        }

        let unwanted = self
            .demand
            .as_ref()
            .is_some_and(|demand| !demand.includes(attrs.metadata()));
        if unwanted || !self.inner.enabled(attrs.metadata()) {
            return self.inner.clone_span(&self.suppressed);
        }

        self.inner.new_span(attrs)
    }

    fn event(&self, event: &Event<'_>) {
        if is_dispatching() {
            return;
        }

        let _guard = DispatchGuard::enter();
        #[cfg(feature = "otlp")]
        if let Some(export) = &self.export {
            // Even a filtered event can need the SDK suppression check.
            after_context();
            export.providers.record(event);
        }

        // Direct Event::dispatch calls skip enabled. LogTracer stores the
        // original target in a field, so check that target instead of "log".
        let original = event.normalized_metadata();
        let metadata = original.as_ref().unwrap_or_else(|| event.metadata());
        if !self.inner.enabled(metadata) || !self.inner.event_enabled(event) {
            return;
        }

        self.inner.event(event);
    }

    fn record(&self, id: &span::Id, values: &span::Record<'_>) {
        if is_dispatching() || id == &self.suppressed {
            return;
        }

        let _guard = DispatchGuard::enter();
        self.inner.record(id, values);
    }

    fn record_follows_from(&self, id: &span::Id, follows: &span::Id) {
        // The trace layer holds both spans' locks at once. Ignore self
        // links and serialize links so opposite directions cannot deadlock.
        if id == follows
            || is_dispatching()
            || id == &self.suppressed
            || follows == &self.suppressed
        {
            return;
        }

        let _guard = DispatchGuard::enter();
        #[cfg(feature = "otlp")]
        let _links = self
            .export
            .as_ref()
            .map(|export| export.links.lock().unwrap_or_else(PoisonError::into_inner));
        self.inner.record_follows_from(id, follows);
    }

    fn enter(&self, id: &span::Id) {
        if !is_dispatching() && id != &self.suppressed {
            self.inner.enter(id);
            #[cfg(feature = "otlp")]
            if self.export.is_some() {
                after_context();
            }
        }
    }

    fn exit(&self, id: &span::Id) {
        if !is_dispatching() && id != &self.suppressed {
            self.inner.exit(id);
        }
    }

    fn clone_span(&self, id: &span::Id) -> span::Id {
        self.inner.clone_span(id)
    }

    fn try_close(&self, id: span::Id) -> bool {
        // Registry releases the parent through the current dispatcher.
        // A child may be dropped under a different thread-local subscriber.
        if dispatcher::get_current(|current| current.is::<Self>()) == Some(false)
            && let Some(owner) = self.owner.get().and_then(WeakDispatch::upgrade)
        {
            return dispatcher::with_default(&owner, || self.inner.try_close(id));
        }

        self.inner.try_close(id)
    }

    fn current_span(&self) -> span::Current {
        self.inner.current_span()
    }
}
