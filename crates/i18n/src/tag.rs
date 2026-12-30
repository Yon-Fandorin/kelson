//! Language tags, such as `zh-Hant-TW`, and how their subtags relate.

use std::{cmp::Reverse, collections::BinaryHeap, fmt};

// A parsed language identifier without extensions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    language: String,
    script: Option<String>,
    region: Option<String>,
    variants: Vec<String>,
}

impl Tag {
    // Parses subtags separated by `-` or `_`, in any letter case.
    pub fn parse(tag: &str) -> Option<Self> {
        let mut subtags = tag.split(['-', '_']).peekable();
        let language = subtags
            .next()
            .filter(|subtag| matches!(subtag.len(), 2 | 3 | 5..=8) && is_alphabetic(subtag))?
            .to_ascii_lowercase();
        let script = subtags
            .next_if(|subtag| subtag.len() == 4 && is_alphabetic(subtag))
            .map(title_case);
        let region = subtags
            .next_if(|subtag| match subtag.len() {
                2 => is_alphabetic(subtag),
                3 => subtag.bytes().all(|byte| byte.is_ascii_digit()),
                _ => false,
            })
            .map(str::to_ascii_uppercase);
        // A heap is less code in a browser than `sort_unstable`. Inserting each variant in its
        // place is less still, but takes quadratic time for the thousands that a request can send.
        let variants = subtags
            .map(|subtag| is_variant(subtag).then(|| subtag.to_ascii_lowercase()))
            .collect::<Option<BinaryHeap<_>>>()?
            .into_sorted_vec();
        if variants.windows(2).any(|pair| pair[0] == pair[1]) {
            return None;
        }

        Some(Self {
            language,
            script,
            region,
            variants,
        })
    }

    // Returns `und`, the tag of no particular language.
    pub fn undetermined() -> Self {
        Self {
            language: "und".to_owned(),
            script: None,
            region: None,
            variants: Vec::new(),
        }
    }

    // Returns whether the tag names no language.
    pub fn is_undetermined(&self) -> bool {
        self.language == "und"
    }

    // Returns whether the tag names a region.
    pub fn has_region(&self) -> bool {
        self.region.is_some()
    }

    // Returns whether the tag names a script or its region implies one.
    pub fn has_script(&self) -> bool {
        self.script().is_some()
    }

    // Returns whether both tags name one language.
    pub fn same_language(&self, other: &Self) -> bool {
        self.language == other.language
    }

    // Returns whether `other` has every subtag written in this tag, as `de-AT-1901` has those
    // of `de-AT`.
    pub fn covers(&self, other: &Self) -> bool {
        self.same_language(other)
            && self
                .script
                .as_ref()
                .is_none_or(|script| other.script.as_ref() == Some(script))
            && self
                .region
                .as_ref()
                .is_none_or(|region| other.region.as_ref() == Some(region))
            && self
                .variants
                .iter()
                .all(|variant| other.variants.contains(variant))
    }

    // Returns the tags that name less than this one does, the most specific first and of two
    // equally long ones the one with a script, such as `zh-Hant` and `zh` for `zh-TW`. One in
    // another script is left out, such as `zh-TW` for `zh-Hans-TW`.
    pub fn parents(&self) -> Vec<Self> {
        let implied = self.with_implied_script();
        let mut parents: Vec<Self> = Vec::new();
        for script in [implied.script.clone(), None] {
            for region in [implied.region.clone(), None] {
                // A parent has all the variants or leaves out the last ones.
                for variants in (0..=implied.variants.len()).rev() {
                    let parent = Self {
                        language: implied.language.clone(),
                        script: script.clone(),
                        region: region.clone(),
                        variants: implied.variants[..variants].to_vec(),
                    };

                    // Without its script, a region may imply another one.
                    let excluded = parent == *self || self.script_conflicts(&parent);
                    if !excluded && !parents.contains(&parent) {
                        parents.push(parent);
                    }
                }
            }
        }

        // The sort is stable, so the order above decides between equally specific tags.
        parents.sort_by_key(Self::preference);

        parents
    }

    // Adds `script` only if the tag has no explicit script.
    pub fn or_script(mut self, script: &str) -> Self {
        self.script.get_or_insert_with(|| script.to_owned());

        self
    }

    // Returns the tag with the script that its region implies written out.
    pub fn with_implied_script(&self) -> Self {
        Self {
            script: self.script().map(str::to_owned),
            ..self.clone()
        }
    }

    // Returns this tag with the script that `other` writes or implies, or `None` when the two
    // name different languages, this tag has a script already or `other` has none.
    pub fn with_script_of(&self, other: &Self) -> Option<Self> {
        if !self.same_language(other) || self.script().is_some() {
            return None;
        }

        Some(Self {
            script: Some(other.script()?.to_owned()),
            ..self.clone()
        })
    }

    // Returns whether the two tags are written in different scripts.
    pub fn script_conflicts(&self, other: &Self) -> bool {
        matches!((self.script(), other.script()), (Some(a), Some(b)) if a != b)
    }

    // Returns whether the two tags name different regions.
    pub fn region_conflicts(&self, other: &Self) -> bool {
        matches!((&self.region, &other.region), (Some(a), Some(b)) if a != b)
    }

    // Returns the number of subtags.
    pub fn specificity(&self) -> usize {
        1 + usize::from(self.script.is_some())
            + usize::from(self.region.is_some())
            + self.variants.len()
    }

    // Returns a sort key that puts more specific tags first, and of two equally long ones the
    // tag with a script.
    pub fn preference(&self) -> Reverse<(usize, bool)> {
        Reverse((self.specificity(), self.script.is_some()))
    }

    // Returns the written script, or for Chinese the one that the region implies.
    fn script(&self) -> Option<&str> {
        let implied = || match (self.language.as_str(), self.region.as_deref()?) {
            ("zh", "HK" | "MO" | "TW") => Some("Hant"),
            ("zh", "CN" | "SG") => Some("Hans"),
            _ => None,
        };

        self.script.as_deref().or_else(implied)
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.language)?;
        let subtags = self.script.iter().chain(&self.region).chain(&self.variants);
        for subtag in subtags {
            write!(f, "-{subtag}")?;
        }

        Ok(())
    }
}

fn is_alphabetic(subtag: &str) -> bool {
    subtag.bytes().all(|byte| byte.is_ascii_alphabetic())
}

// Returns whether `subtag` is five to eight letters or digits, or four that start with a digit.
fn is_variant(subtag: &str) -> bool {
    let alphanumeric = subtag.bytes().all(|byte| byte.is_ascii_alphanumeric());

    match subtag.len() {
        4 => alphanumeric && subtag.starts_with(|c: char| c.is_ascii_digit()),
        5..=8 => alphanumeric,
        _ => false,
    }
}

// Returns a script subtag in its usual spelling, such as `Hant`.
fn title_case(script: &str) -> String {
    let mut script = script.to_ascii_lowercase();
    if let Some(first) = script.get_mut(..1) {
        first.make_ascii_uppercase();
    }

    script
}
