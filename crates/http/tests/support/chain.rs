use std::panic;

// A panic payload whose destructor panics again: dropping `Chain(n)` panics
// with `Chain(n - 1)` while `n` is positive.
#[derive(Clone, Debug)]
pub struct Chain(pub u8);

impl Drop for Chain {
    fn drop(&mut self) {
        if let Some(next) = self.0.checked_sub(1) {
            panic::panic_any(Self(next));
        }
    }
}
