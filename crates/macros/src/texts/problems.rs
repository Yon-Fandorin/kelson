//! Collects the mistakes of one `texts!` call, so that one build reports them all.

use std::collections::BTreeSet;

use proc_macro2::Span;

pub struct Problems {
    // The span that reports a mistake in the files, which have none of their own.
    span: Span,
    reported: BTreeSet<String>,
    errors: Option<syn::Error>,
}

impl Problems {
    pub fn new(span: Span) -> Self {
        Self {
            span,
            reported: BTreeSet::new(),
            errors: None,
        }
    }

    // Reports `message` once, although two paths through the files may reach it.
    pub fn push(&mut self, message: String) {
        if !self.reported.insert(message.clone()) {
            return;
        }

        let error = syn::Error::new(self.span, message);
        match &mut self.errors {
            Some(all) => all.combine(error),
            None => self.errors = Some(error),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.errors.is_none()
    }

    pub fn finish(self) -> Option<syn::Error> {
        self.errors
    }
}
