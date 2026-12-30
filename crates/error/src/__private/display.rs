use std::{
    fmt,
    path::{self, Path, PathBuf},
};

// A field wrapper on which the generated code selects the formatter. A method on the user's
// field must never decide which text goes into a public error.
#[derive(Debug)]
pub struct DisplayField<T>(pub T);

impl<T: fmt::Display> DisplayField<T> {
    pub fn __kelson_display(self) -> T {
        self.0
    }
}

// Only standard paths and references to them get the fallback formatter.
// A user type that implements `AsRef<Path>` may keep that path private.
trait StandardPath: AsRef<Path> {}

impl StandardPath for Path {}

impl StandardPath for PathBuf {}

impl<T: StandardPath + ?Sized> StandardPath for &T {}

impl<T: StandardPath + ?Sized> StandardPath for &mut T {}

// The generated code imports this fallback for fields without `Display`.
pub trait DisplayPath<'a> {
    fn __kelson_display(self) -> path::Display<'a>;
}

impl<'a, T: StandardPath + ?Sized> DisplayPath<'a> for DisplayField<&'a T> {
    fn __kelson_display(self) -> path::Display<'a> {
        self.0.as_ref().display()
    }
}
