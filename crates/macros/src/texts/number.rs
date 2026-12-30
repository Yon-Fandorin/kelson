//! The numbers that the files write.

// A number that a file writes. Two are one number if their values and the counts of digits after
// their points are, as in Fluent.
#[derive(Clone, Debug)]
pub struct Number {
    // The number as a text shows it, such as `7` for `007`.
    pub text: String,
    value: f64,
    decimals: Option<usize>,
}

impl Number {
    pub fn parse(written: &str) -> Self {
        // The parser takes digits with an optional sign and point only.
        let value: f64 = written.parse().unwrap_or(f64::NAN);
        let decimals = written.split_once('.').map(|(_, decimals)| decimals.len());
        let mut text = value.to_string();
        // Keep the zeros that the file writes after the point.
        if let Some(decimals) = decimals {
            let shown = text.split_once('.').map(|(_, shown)| shown.len());
            if shown.is_none() {
                text.push('.');
            }

            text.push_str(&"0".repeat(decimals.saturating_sub(shown.unwrap_or(0))));
        }

        Self {
            text,
            value,
            decimals,
        }
    }

    // Returns the key of a branch for this number, by which a value chooses it while the program
    // runs. Zero has no sign there.
    pub fn key(self) -> String {
        if self.text == "-0" {
            return "0".to_owned();
        }

        self.text
    }
}

impl PartialEq for Number {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value && self.decimals == other.decimals
    }
}

// Returns why a numeric literal may lose precision in Fluent. Fluent stores numbers as
// `f64` and scales the fractional part by powers of ten in a `u64`.
pub fn check_literal(value: &str) -> Result<(), String> {
    const MAX_DIGITS: usize = 19;
    // The largest integer that `f64` can represent exactly along with both of its neighbors.
    const MAX_EXACT: u64 = (1 << 53) - 1;

    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > MAX_DIGITS {
        return Err(format!(
            "`{value}` has more than {MAX_DIGITS} digits after the point"
        ));
    }

    let magnitude = whole.trim_start_matches('-').parse::<u64>();
    if !magnitude.is_ok_and(|n| {
        n < MAX_EXACT || (n == MAX_EXACT && fraction.bytes().all(|digit| digit == b'0'))
    }) {
        return Err(format!(
            "`{value}` is beyond ±(2⁵³−1), where Fluent can lose precision. Write it as text."
        ));
    }

    Ok(())
}
