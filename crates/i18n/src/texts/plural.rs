//! The plural rule of a language and the digits it reads.

// Returns the plural category of the number with these digits, such as `one`.
pub type Plural = fn(&str) -> &'static str;

// The operands of UTS #35 that the cardinal plural rules of CLDR choose by.
#[derive(Debug)]
pub struct Operands {
    // The digits before the point.
    pub i: u64,

    // How many digits are after the point.
    pub v: u64,

    // The digits after the point.
    pub f: u64,

    // The digits after the point without the zeros at their end.
    pub t: u64,
}

impl Operands {
    // Reads them from the digits of a number, such as `-1.50`.
    #[must_use]
    pub fn new(number: &str) -> Self {
        let number = number.trim_start_matches('-');
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));

        Self {
            i: whole.parse().unwrap_or_else(|_| huge(whole)),
            v: u64::try_from(fraction.len()).unwrap_or(u64::MAX),
            f: fraction.parse().unwrap_or(0),
            t: fraction.trim_end_matches('0').parse().unwrap_or(0),
        }
    }
}

// CLDR rules compare a whole number with small numbers or take it modulo a power of ten.
// When the number exceeds `u64`, prefixing its last 18 digits with a 1 gives the same category.
fn huge(whole: &str) -> u64 {
    const KEPT_DIGITS: usize = 18;
    const ABOVE: u64 = 1_000_000_000_000_000_000;

    whole
        .get(whole.len().saturating_sub(KEPT_DIGITS)..)
        .and_then(|digits| digits.parse::<u64>().ok())
        .map_or(u64::MAX, |digits| ABOVE + digits)
}
