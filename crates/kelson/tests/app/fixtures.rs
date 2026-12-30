//! Configuration sections and warning details shared by several scenarios.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use kelson::{
    Context,
    config::{serde::Deserialize, validator::Validate},
};

use crate::probe::LIMIT;

#[derive(Deserialize, Validate)]
#[serde(crate = "kelson::config::serde")]
#[validate(crate = "kelson::config::validator")]
pub struct Shop {
    #[validate(range(min = 1))]
    pub orders: usize,
}

#[derive(Deserialize, Validate)]
#[serde(crate = "kelson::config::serde")]
#[validate(crate = "kelson::config::validator")]
pub struct SlowShop {
    #[serde(deserialize_with = "pause_startup")]
    #[validate(range(min = 1))]
    orders: usize,
}

fn pause_startup<'de, D: serde::Deserializer<'de>>(input: D) -> Result<usize, D::Error> {
    fs::write("validating", []).unwrap();
    let start = Instant::now();
    while !Path::new("resume").exists() {
        assert!(start.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(5));
    }

    usize::deserialize(input)
}

// Returns the key and reason of each warning.
pub fn warnings(cx: &Context) -> Vec<(&str, &str)> {
    cx.warnings()
        .iter()
        .map(|warning| (warning.key.as_str(), warning.reason))
        .collect()
}
