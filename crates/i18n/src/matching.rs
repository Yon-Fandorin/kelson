//! The language that serves one requested tag.

use crate::tag::Tag;

// Chooses among `offered` for `request`. The requested tag or a more specific one comes first,
// then a parent, then another region or variant. Below the first step, a request that names or
// implies a script takes the languages that do so too before the others. A language in another
// script is never chosen, and equally good ones keep the offered order.
pub fn best_match<'a, T: Copy>(
    request: &Tag,
    offered: impl Iterator<Item = (&'a Tag, T)> + Clone,
) -> Option<T> {
    let candidates =
        offered.filter(|(tag, _)| request.same_language(tag) && !request.script_conflicts(tag));
    // Most ranges of a long header have no candidate, and each step below reads the list again.
    candidates.clone().next()?;

    // The tag itself comes first, then the most specific language within it.
    let direct = candidates
        .clone()
        .find(|(tag, _)| *tag == request)
        .or_else(|| preferred(candidates.clone().filter(|(tag, _)| request.covers(tag))));
    if let Some((_, language)) = direct {
        return Some(language);
    }

    // With its implied script, `zh-TW` has `zh-Hant` as a parent.
    let implied = request.with_implied_script();

    // The listed `zh` may be in either script, so `zh-HK` takes `zh-TW` before it.
    let in_script = implied.has_script() && candidates.clone().any(|(tag, _)| tag.has_script());
    let candidates = candidates.filter(move |(tag, _)| !in_script || tag.has_script());

    let parent = preferred(candidates.clone().filter(|(tag, _)| tag.covers(&implied)));
    if let Some((_, parent)) = parent {
        return Some(parent);
    }

    // `und` names no language, so no other region stands in for it.
    if request.is_undetermined() {
        return None;
    }

    // Of the other languages, one whose region does not contradict the request comes first.
    let agreeing = candidates
        .clone()
        .filter(|(tag, _)| !request.region_conflicts(tag));

    preferred(agreeing)
        .or_else(|| preferred(candidates))
        .map(|(_, language)| language)
}

// Returns the offered parents of `request`, the most specific first. A parent in another script
// is not one.
#[cfg(feature = "texts")]
pub fn parents<'a, T: Copy>(
    request: &Tag,
    offered: impl IntoIterator<Item = (&'a Tag, T)>,
) -> Vec<T> {
    // With its implied script, `zh-TW` has `zh-Hant` as a parent.
    let implied = request.with_implied_script();
    let mut rest: Vec<_> = offered
        .into_iter()
        .filter(|(tag, _)| {
            *tag != request && !request.script_conflicts(tag) && tag.covers(&implied)
        })
        .collect();

    let mut parents = Vec::with_capacity(rest.len());
    while let Some((_, index)) = preferred(rest.iter().map(|&(tag, _)| tag).zip(0..)) {
        parents.push(rest.remove(index).1);
    }

    parents
}

// Returns the most specific of `candidates`, and of equally specific ones the first. It stands in
// for a sort, which is much code in a browser.
fn preferred<'a, T>(candidates: impl Iterator<Item = (&'a Tag, T)>) -> Option<(&'a Tag, T)> {
    candidates.min_by_key(|(tag, _)| tag.preference())
}
