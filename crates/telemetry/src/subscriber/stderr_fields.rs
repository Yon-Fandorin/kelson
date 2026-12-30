//! Keeps the span fields that pretty standard error formats apart from those of an application
//! layer.

use std::{fmt, mem};

use tracing_core::span::Record;
use tracing_subscriber::{
    field::RecordFields,
    fmt::{
        FormatFields, FormattedFields,
        format::{Pretty, Writer},
    },
};

// The fmt layer stores a span's formatted fields in the span under the type of its field
// formatter. An application layer with the pretty formatter would share and extend that text, so
// standard error could print a field twice or with that layer's terminal colors. Sharing the JSON
// formatter is harmless, because it merges fields by name and has no colors.
#[derive(Default)]
pub struct StderrFields(Pretty);

impl<'writer> FormatFields<'writer> for StderrFields {
    fn format_fields<R: RecordFields>(&self, writer: Writer<'writer>, fields: R) -> fmt::Result {
        self.0.format_fields(writer, fields)
    }

    fn add_fields(
        &self,
        current: &'writer mut FormattedFields<Self>,
        fields: &Record<'_>,
    ) -> fmt::Result {
        // The pretty formatter separates late fields its own way.
        let mut inner = FormattedFields::<Pretty>::new(mem::take(&mut current.fields));
        let result = self.0.add_fields(&mut inner, fields);
        current.fields = inner.fields;

        result
    }
}
