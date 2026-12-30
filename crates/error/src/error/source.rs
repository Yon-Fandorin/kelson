use std::{error::Error as StdError, fmt};

// The underlying error and the contexts added to it. Both `#[source]` and boxed conversions
// expose this layer only when it has context.
#[derive(Debug)]
pub struct WithContext {
    // Context added with `Error::context`, innermost first.
    pub contexts: Vec<String>,
    pub source: Box<dyn StdError + Send + Sync + 'static>,
}

impl fmt::Display for WithContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut contexts = self.contexts.iter().rev();
        if let Some(first) = contexts.next() {
            f.write_str(first)?;
        }

        for context in contexts {
            write!(f, ": {context}")?;
        }

        Ok(())
    }
}

impl StdError for WithContext {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&*self.source)
    }
}
