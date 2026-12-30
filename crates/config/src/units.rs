use std::time::Duration;

use serde::{
    Deserialize, Deserializer,
    de::{Error, Unexpected},
};

// The decoder recognizes a unit error by these texts and picks its reason from them.
pub const QUANTITY: &str = "a setting with units";

pub const DURATION_FORMAT: &str = "digits followed by ns, us, ms, s, m, h or d";

pub const DURATION_RANGE: &str = "a value that fits in Duration";

pub const SIZE_FORMAT: &str = "digits followed by B, KiB, MiB, GiB or TiB";

pub const SIZE_RANGE: &str = "a byte count that fits in u64";

/// Reads a string such as `"30s"` into a [`Duration`] with Serde's `deserialize_with`.
///
/// Append one of `ns`, `us`, `ms`, `s`, `m`, `h` or `d` to one or more ASCII decimal
/// digits. A minute is 60 seconds and a day is 24 hours. Zero and leading zeros
/// are valid. To express half a second, use `"500ms"`.
///
/// # Errors
///
/// Returns an error if Serde cannot decode a string, the syntax is invalid
/// or the duration exceeds [`Duration::MAX`].
pub fn deserialize_duration<'de, D: Deserializer<'de>>(decoder: D) -> Result<Duration, D::Error> {
    const NANOS_PER_SECOND: u128 = 1_000_000_000;

    let text = String::deserialize(decoder)?;
    let invalid = || D::Error::invalid_value(Unexpected::Other(QUANTITY), &DURATION_FORMAT);
    let (digits, unit) = split_quantity(&text).ok_or_else(invalid)?;
    let scale = match unit {
        "ns" => 1,
        "us" => 1_000,
        "ms" => 1_000_000,
        "s" => NANOS_PER_SECOND,
        "m" => 60 * NANOS_PER_SECOND,
        "h" => 3_600 * NANOS_PER_SECOND,
        "d" => 86_400 * NANOS_PER_SECOND,
        _ => return Err(invalid()),
    };

    let overflow = || D::Error::invalid_value(Unexpected::Other(QUANTITY), &DURATION_RANGE);
    let nanos = digits
        .parse::<u128>()
        .ok()
        .and_then(|n| n.checked_mul(scale))
        .ok_or_else(overflow)?;
    let seconds = u64::try_from(nanos / NANOS_PER_SECOND).map_err(|_| overflow())?;
    let subsecond = (nanos % NANOS_PER_SECOND) as u32;

    Ok(Duration::new(seconds, subsecond))
}

/// Reads a string such as `"2MiB"` into a byte count with Serde's `deserialize_with`.
///
/// Append one of `B`, `KiB`, `MiB`, `GiB` or `TiB` to one or more ASCII decimal digits.
/// Each unit is 1024 times the previous one. Zero and leading zeros are valid.
///
/// # Errors
///
/// Returns an error if Serde cannot decode a string, the syntax is invalid
/// or the byte count exceeds [`u64::MAX`].
pub fn deserialize_byte_size<'de, D: Deserializer<'de>>(decoder: D) -> Result<u64, D::Error> {
    let text = String::deserialize(decoder)?;
    let invalid = || D::Error::invalid_value(Unexpected::Other(QUANTITY), &SIZE_FORMAT);
    let (digits, unit) = split_quantity(&text).ok_or_else(invalid)?;
    let scale = match unit {
        "B" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        "TiB" => 1 << 40,
        _ => return Err(invalid()),
    };

    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(scale))
        .ok_or_else(|| D::Error::invalid_value(Unexpected::Other(QUANTITY), &SIZE_RANGE))
}

fn split_quantity(text: &str) -> Option<(&str, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit())?;

    (end > 0).then(|| text.split_at(end))
}
