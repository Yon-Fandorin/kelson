//! Recognizes field types and determines how templates and translations use each field.

use syn::{
    GenericArgument, Ident, Member, PathArguments, Type, TypeGroup, TypeParen, TypePath,
    ext::IdentExt,
};

use super::super::template::Target;

pub struct Field {
    pub member: Member,
    // The position, which determines hygienic bindings in generated code.
    pub index: usize,
    pub ty: Type,
    pub source: bool,
    pub from: bool,
    pub option: Option<FieldOption>,
}

impl Field {
    // Checks whether the field can supply a translation argument. Only named fields qualify.
    // Sources, backtraces, and fields marked with `skip`, `violations`, or `retry_after` are
    // excluded. Callers skip internal errors before this check.
    pub fn is_arg(&self) -> bool {
        matches!(self.member, Member::Named(_))
            && !self.source
            && self.option.is_none()
            && !self.is_backtrace()
    }

    // Returns the name that templates and arguments use: the field name without `r#`, or the
    // tuple index.
    pub fn name(&self) -> String {
        match &self.member {
            Member::Named(ident) => ident.unraw().to_string(),
            Member::Unnamed(index) => index.index.to_string(),
        }
    }

    // Returns whether a template placeholder with this target refers to the field.
    pub fn matches(&self, target: &Target) -> bool {
        match target {
            Target::Named(name) => self.name() == *name,
            Target::Index(index) => self.name() == index.to_string(),
        }
    }

    // Recognizes any path ending in `Backtrace`, including references to that type.
    pub fn is_backtrace(&self) -> bool {
        last_segment(&self.ty).is_some_and(|name| name == "Backtrace")
    }

    // Returns `T` for a type written as `Option<T>`, `std::option::Option<T>`, or
    // `core::option::Option<T>`. A macro sees only tokens, so it does not recognize an alias.
    pub fn optional_type(&self) -> Option<&Type> {
        let mut ty = &self.ty;
        // A type forwarded by macro_rules! can have invisible delimiters.
        while let Type::Group(TypeGroup { elem, .. }) | Type::Paren(TypeParen { elem, .. }) = ty {
            ty = elem;
        }

        let Type::Path(TypePath {
            qself: None, path, ..
        }) = ty
        else {
            return None;
        };

        let names: Vec<String> = path
            .segments
            .iter()
            .map(|segment| segment.ident.unraw().to_string())
            .collect();
        let is_option = match names.as_slice() {
            [name] => name == "Option" && path.leading_colon.is_none(),
            [root, module, name] => {
                (root == "std" || root == "core") && module == "option" && name == "Option"
            },
            _ => false,
        };

        if !is_option {
            return None;
        }

        let PathArguments::AngleBracketed(arguments) = &path.segments.last()?.arguments else {
            return None;
        };

        match arguments.args.first() {
            Some(GenericArgument::Type(inner)) if arguments.args.len() == 1 => Some(inner),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FieldOption {
    Skip,
    Violations,
    RetryAfter,
}

fn last_segment(mut ty: &Type) -> Option<Ident> {
    loop {
        ty = match ty {
            // A type forwarded by macro_rules! can have invisible delimiters.
            Type::Group(group) => &group.elem,
            Type::Paren(paren) => &paren.elem,
            Type::Reference(reference) => &reference.elem,
            Type::Path(path) => return Some(path.path.segments.last()?.ident.unraw()),
            _ => return None,
        };
    }
}
