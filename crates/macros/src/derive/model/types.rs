//! The model of an error definition, which the generators read.

use proc_macro2::Span;
use syn::{DeriveInput, Ident, LitInt, LitStr};

use super::{
    super::template::Template,
    field::{Field, FieldOption},
};

pub struct Model<'a> {
    pub input: &'a DeriveInput,
    pub variants: Vec<Variant>,
    pub helpers: bool,
}

pub struct Variant {
    // The identifier of a variant, `None` for a struct.
    pub ident: Option<Ident>,
    pub style: Style,
    pub fields: Vec<Field>,
    pub spec: Spec,
    pub span: Span,
}

impl Variant {
    pub fn field_with(&self, option: FieldOption) -> Option<&Field> {
        self.fields
            .iter()
            .find(|field| field.option == Some(option))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Named,
    Tuple,
    Unit,
}

pub enum Spec {
    Transparent,
    Normal(Box<Normal>),
}

pub struct Normal {
    pub kind: Ident,
    pub code: String,
    pub constant: Ident,
    pub display: LitStr,
    pub display_template: Template,
    pub message: Option<(LitStr, Template)>,
    pub help: Option<(LitStr, Template)>,
    // `true` selects `backoff`, `false` selects `never`, and `None` uses the kind's default.
    pub retry: Option<bool>,
    pub status: Option<LitInt>,
}

impl Normal {
    pub fn is_internal(&self) -> bool {
        self.kind == "Internal"
    }
}
