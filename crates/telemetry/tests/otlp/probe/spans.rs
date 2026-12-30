use std::{cell::OnceCell, fmt, sync::Barrier, thread};

use kelson_telemetry::Config;
use tracing::{
    Span,
    dispatcher::{self, Dispatch},
    field, subscriber,
};
use tracing_subscriber::Registry;

use super::steps::init;

pub fn close_under_other_subscribers(config: Config) {
    let handle = init(config.level("off")).unwrap();
    let parent = tracing::info_span!("parent");
    let first = tracing::info_span!(parent: &parent, "first");
    let second = tracing::info_span!(parent: &parent, "second");
    drop(parent);

    subscriber::with_default(Registry::default(), || drop(first));
    dispatcher::with_default(&Dispatch::none(), || drop(second));

    handle.shutdown().unwrap();
}

pub fn link_opposing_spans(config: Config) {
    // Enough links for the two threads to meet between the trace layer's two span locks.
    const LINKS: usize = 10_000;

    let handle = init(config).unwrap();
    {
        let left = tracing::info_span!("left");
        let right = tracing::info_span!("right");
        let start = Barrier::new(2);
        thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                for _ in 0..LINKS {
                    left.follows_from(&right);
                }
            });
            start.wait();
            for _ in 0..LINKS {
                right.follows_from(&left);
            }
        });
    }

    handle.shutdown().unwrap();
}

struct RecursiveField<'a>(&'a Span);

impl fmt::Debug for RecursiveField<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.record("nested", 1);
        let metadata = self.0.metadata().unwrap();
        drop(Span::child_of(
            self.0.id(),
            metadata,
            &metadata.fields().value_set(&[]),
        ));
        let _entered = self.0.enter();

        f.write_str("outer value")
    }
}

pub fn link_spans(config: Config) {
    let handle = init(config).unwrap();
    {
        let left = tracing::info_span!("left", outer = field::Empty, nested = field::Empty);
        let right = tracing::info_span!("right");
        left.record("outer", field::debug(RecursiveField(&left)));
        left.in_scope(|| {
            tracing::info!(target: "hyper::client", field = ?RecursiveField(&left), "local recursive field");
        });
        left.follows_from(left.id());
        left.follows_from(&right);
        right.follows_from(&left);
    }

    handle.shutdown().unwrap();
}

pub fn exercise_suppressed_span(config: Config) {
    let handle = init(config.level("shop=info,kelson::telemetry::export=trace")).unwrap();
    {
        let outer = tracing::info_span!(target: "shop", "visible_outer", outer = field::Empty);
        let _entered = outer.enter();
        let value = ReentrantRoot {
            outer: &outer,
            root: OnceCell::new(),
        };

        outer.record("outer", field::debug(&value));
        let root = value.root.get().expect("missing reentrant span");
        assert!(root.id().is_some());
        tracing::info!(target: "shop", parent: root, "with internal suppressed parent");
    }

    {
        let user = tracing::trace_span!(
            target: "kelson::telemetry::export",
            "suppressed",
            marker = "user-marker"
        );
        let _entered = user.enter();
        tracing::info!(target: "shop", "inside user suppressed span");
    }

    handle.shutdown().unwrap();
}

struct ReentrantRoot<'a> {
    outer: &'a Span,
    root: OnceCell<Span>,
}

impl fmt::Debug for ReentrantRoot<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.root.get_or_init(|| {
            let metadata = self.outer.metadata().unwrap();
            let fields = metadata.fields();
            let outer = fields.field("outer").unwrap();
            let value = "nested value";

            Span::new_root(
                metadata,
                &fields.value_set(&[(&outer, Some(&value as &dyn field::Value))]),
            )
        });

        f.write_str("outer value")
    }
}
