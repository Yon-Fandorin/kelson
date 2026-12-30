use std::{collections::BTreeMap, mem};

use figment::value::{Dict, dict};

// Another dependency can enable Figment's `preserve_order`. Keep the first error, warnings and
// the order in which Serde reads enum tags and their contents independent of insertion order.
pub fn in_key_order(fields: &mut Dict) -> dict::IterMut<'_> {
    if !fields.keys().is_sorted() {
        let sorted: BTreeMap<_, _> = mem::take(fields).into_iter().collect();
        *fields = sorted.into();
    }

    fields.iter_mut()
}
