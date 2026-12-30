//! What the walk keeps as it follows references.

use fluent_syntax::ast::{Pattern, Variant, VariantKey};

use super::Summary;

// Kept each time, the list would double at every message that shows another in two branches.
#[test]
fn a_select_that_is_reached_again_is_read_once() {
    let select = |name| {
        [Variant {
            key: VariantKey::Identifier { name },
            value: Pattern {
                elements: Vec::new(),
            },
            default: true,
        }]
    };

    let (one, two) = (select("one"), select("two"));

    let mut summary = Summary::default();
    for variants in [&one, &one, &two, &one] {
        let mut reached = Summary::default();
        reached.reads.insert("n", vec![variants.as_slice()]);
        summary.need(reached);
    }

    assert_eq!(summary.reads["n"].len(), 2);
}
