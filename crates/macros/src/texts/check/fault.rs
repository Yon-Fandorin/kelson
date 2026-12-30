//! A mistake that the checks find in the files of one language.

pub struct Fault<'a> {
    // The part of a file that has the mistake, which tells where it is.
    pub at: &'a str,
    pub problem: String,
}
