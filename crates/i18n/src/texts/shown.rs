//! Values as a text shows them and the branches they can choose.

use std::borrow::Cow;

// A value as a text shows it.
pub struct Shown<'a> {
    pub text: Cow<'a, str>,

    // Whether it chooses a branch by number or plural category.
    pub by_number: bool,

    // Whether it chooses a branch by name. Only text can, even when a number prints as `NaN`
    // or `inf`.
    pub by_name: bool,
}

impl<'a> Shown<'a> {
    // Returns a whole number as it is shown.
    pub fn integer(number: i64) -> Self {
        // Integers outside the safe range take the default branch because other Fluent tools
        // may round them to fit an `f64`.
        const MAX_EXACT: u64 = (1 << 53) - 1;

        Self {
            text: number.to_string().into(),
            by_number: number.unsigned_abs() <= MAX_EXACT,
            by_name: false,
        }
    }

    // Returns a number that may have a fraction as it is shown. `decimal_plurals` says whether one
    // with a fraction chooses by its plural category in the language. Only the arguments of errors
    // are such, so that a program which shows texts alone holds no code that writes an `f64`.
    pub fn float(number: f64, decimal_plurals: bool) -> Self {
        Self {
            text: number.to_string().into(),
            by_number: number.is_finite() && (decimal_plurals || number.fract() == 0.0),
            by_name: false,
        }
    }

    // Returns a text, which chooses by name alone.
    pub fn words(text: &'a str) -> Self {
        Self {
            text: Cow::Borrowed(text),
            by_number: false,
            by_name: true,
        }
    }
}
