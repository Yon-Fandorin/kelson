//! The language that an `Accept-Language` value prefers.

use std::cmp::Reverse;

use crate::{extensions::parse_with_extensions, matching::best_match, tag::Tag};

// Chooses among `offered` for the header value `header`. When the header asks for none of them,
// this is the first one that it does not refuse, and `None` when it refuses them all.
pub fn select<'a, T: Copy>(
    header: &str,
    offered: impl IntoIterator<Item = (&'a Tag, T)>,
) -> Option<T> {
    let mut ranges: Vec<_> = header.split(',').filter_map(Range::parse).collect();
    // The sort is stable, so the request order decides between equal weights.
    ranges.sort_by(|a, b| b.weight.total_cmp(&a.weight));

    // Each language answers to the most specific range that covers it, so `fr` cannot override
    // `fr-CA;q=0.1`.
    let mut groups: Vec<_> = ranges.iter().map(|_| Vec::new()).collect();
    let mut unmatched = Vec::new();
    let mut wildcard = Vec::new();
    let mut fallback = None;
    for (tag, language) in offered {
        if refuses_implied_script(&ranges, tag) {
            continue;
        }

        match owner(&ranges, tag) {
            None => unmatched.push((tag, language)),
            // A refused language is neither chosen nor a fallback.
            Some((_, range)) if range.weight == 0.0 => continue,
            Some((_, range)) if range.tag.is_none() => wildcard.push((tag, language)),
            Some((index, _)) => groups[index].push((tag, language)),
        }

        fallback.get_or_insert(language);
    }

    for (index, (range, candidates)) in ranges.iter().zip(&groups).enumerate() {
        if range.weight == 0.0 {
            break;
        }

        let Some(requested) = &range.tag else {
            if let Some(&(_, language)) = wildcard.first() {
                return Some(language);
            }

            continue;
        };

        if let Some(language) = match_range(requested, &ranges[..index], candidates) {
            return Some(language);
        }

        // A positive wildcard lends only parents, including `zh-Hant` for `zh-TW`.
        let implied = requested.with_implied_script();
        let is_parent = |(tag, _): &(&Tag, T)| tag.covers(&implied);
        let mut borrowed = unmatched.clone();
        borrowed.extend(wildcard.iter().copied().filter(is_parent));
        if best_match(requested, borrowed.iter().copied()).is_none() {
            continue;
        }

        // Waiting for a match before checking lower ranges for closer parents keeps the search
        // linear in the number of ranges.
        let lower = &groups[index + 1..];
        borrowed.extend(lower.iter().flatten().copied().filter(is_parent));

        return best_match(requested, borrowed.iter().copied());
    }

    fallback
}

// Returns the most specific of `ranges` that covers `language`, with its index. Of a range that
// the header repeats, this is the one with the highest weight, which comes first.
fn owner<'r>(ranges: &'r [Range], language: &Tag) -> Option<(usize, &'r Range)> {
    ranges
        .iter()
        .enumerate()
        .filter(|(_, range)| range.covers(language))
        .max_by_key(|(index, range)| (range.specificity(), Reverse(*index)))
}

// Returns whether the header refuses the script that the region of `language` implies, as
// `zh-Hant;q=0` does for `zh-TW`, and does not ask for that region.
fn refuses_implied_script(ranges: &[Range], language: &Tag) -> bool {
    let implied = language.with_implied_script();
    let refused = owner(ranges, &implied)
        .is_some_and(|(_, range)| range.weight == 0.0 && !range.covers(language));

    refused
        && !ranges
            .iter()
            .any(|range| range.weight > 0.0 && range.names_region() && range.covers(&implied))
}

// Chooses among `candidates` for the range `requested`, which follows the ranges `higher`. A
// range without a script first takes the script of a higher range of its language, so `zh` after
// `zh-TW` asks for `zh-Hant`, and for any `zh` only when nothing serves that.
fn match_range<T: Copy>(requested: &Tag, higher: &[Range], candidates: &[(&Tag, T)]) -> Option<T> {
    // Only a range that finds a language looks at the higher ones, so a long header stays linear.
    let as_written = best_match(requested, candidates.iter().copied())?;
    let in_higher_script = higher
        .iter()
        .filter_map(|range| range.tag.as_ref())
        .find_map(|tag| requested.with_script_of(tag))
        .and_then(|narrowed| best_match(&narrowed, candidates.iter().copied()));

    in_higher_script.or(Some(as_written))
}

// One item of the header: a language or `*`, with its weight.
struct Range {
    // The requested language, or `None` for `*`.
    tag: Option<Tag>,

    // The weight, from 0, which refuses the language, to 1.
    weight: f32,
}

impl Range {
    // Parses an item such as `ko-KR;q=0.8`.
    fn parse(item: &str) -> Option<Self> {
        let mut parts = item.split(';');
        let tag = match parts.next()?.trim() {
            "*" => None,
            tag => Some(parse_with_extensions(tag)?),
        };

        let weight = match parts.next() {
            None => 1.0,
            Some(parameter) => {
                let (key, value) = parameter.split_once('=')?;
                if !key.trim().eq_ignore_ascii_case("q") || parts.next().is_some() {
                    return None;
                }

                value.trim().parse().ok()?
            },
        };

        (0.0..=1.0)
            .contains(&weight)
            .then_some(Self { tag, weight })
    }

    fn covers(&self, language: &Tag) -> bool {
        self.tag.as_ref().is_none_or(|tag| tag.covers(language))
    }

    fn names_region(&self) -> bool {
        self.tag.as_ref().is_some_and(Tag::has_region)
    }

    // Returns the number of subtags, none for `*`.
    fn specificity(&self) -> usize {
        self.tag.as_ref().map_or(0, Tag::specificity)
    }
}
