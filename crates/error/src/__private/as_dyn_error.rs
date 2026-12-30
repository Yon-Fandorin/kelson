use std::error::Error as StdError;

// A source field as `&dyn Error`, whether the field is a concrete error, a boxed trait object,
// or a kelson `Error`. Generated code uses method syntax so autoderef reaches the error in a `Box`.
pub trait AsDynError<'a> {
    fn __kelson_as_dyn_error(&self) -> &(dyn StdError + 'a);
}

impl<'a, T: StdError + 'a> AsDynError<'a> for T {
    fn __kelson_as_dyn_error(&self) -> &(dyn StdError + 'a) {
        self
    }
}

impl<'a> AsDynError<'a> for dyn StdError + 'a {
    fn __kelson_as_dyn_error(&self) -> &(dyn StdError + 'a) {
        self
    }
}

impl<'a> AsDynError<'a> for dyn StdError + Send + 'a {
    fn __kelson_as_dyn_error(&self) -> &(dyn StdError + 'a) {
        self
    }
}

impl<'a> AsDynError<'a> for dyn StdError + Send + Sync + 'a {
    fn __kelson_as_dyn_error(&self) -> &(dyn StdError + 'a) {
        self
    }
}
